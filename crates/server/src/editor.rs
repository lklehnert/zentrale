//! An editor lease is scoped to one chat and one authenticated account.
use super::*;
use axum::{
    extract::{Path, Request as Incoming},
    response::Html,
};
use hyper_util::rt::TokioIo;
use std::os::unix::fs::DirBuilderExt;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use tokio::{io::AsyncReadExt, net::UnixStream};

const FAILED: &str = "Die VS-Code-Sitzung ist nicht verfügbar.";
const READY: &[u8] = b"ZENTRALE_EDITOR_READY\n";

pub struct Bridge {
    pub prefix: String,
    nonce: String,
    directory: PathBuf,
}
impl Bridge {
    fn new(chat: &str, nonce: String, local: bool) -> Result<Self> {
        let directory = if local {
            PathBuf::from(format!("/dev/shm/zentrale-editor-{nonce}"))
        } else {
            let path = PathBuf::from(format!("/dev/shm/zentrale-view-{nonce}"));
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .map_err(|_| FAILED)?;
            path
        };
        Ok(Self {
            prefix: format!("/ide/{chat}/{nonce}"),
            nonce,
            directory,
        })
    }

    fn path(&self) -> PathBuf {
        self.directory.join("browser")
    }

    pub fn forwarding(&self) -> String {
        format!(
            "{}:/dev/shm/zentrale-editor-{}/browser",
            self.path().display(),
            self.nonce,
        )
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.path());
        let _ = std::fs::remove_file(self.directory.join("guest"));
        let _ = std::fs::remove_dir(&self.directory);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Starting,
    Ready,
    Closed,
}

struct Session {
    owner: String,
    cookie: String,
    chat: String,
    bridge: Bridge,
    grant: workspace::Grant,
    stage: watch::Sender<Stage>,
    busy: AtomicUsize,
    seen: AtomicU64,
}

impl Session {
    fn description(&self) -> Value {
        json!({"id":self.bridge.nonce,"url":format!("{}/",self.bridge.prefix)})
    }

    fn touch(&self) {
        self.seen.store(now().max(0) as u64, Ordering::Relaxed);
    }

    fn current(&self, app: &App) -> bool {
        let Ok(store) = app.store() else {
            return false;
        };
        app.account(&store.db, &self.cookie)
            .ok()
            .flatten()
            .is_some_and(|user| user["id"] == self.owner)
            && self.grant.check(&store.db).is_ok()
    }

    fn close(&self, app: &App) {
        self.stage.send_replace(Stage::Closed);
        if let Ok(mut editors) = app.editors.0.lock()
            && editors
                .get(&self.chat)
                .is_some_and(|s| s.bridge.nonce == self.bridge.nonce)
        {
            editors.remove(&self.chat);
        }
    }

    async fn run(self: Arc<Self>, app: App) {
        let mut stage = self.stage.subscribe();
        let launch = async {
            let mut worker = self.grant.editor(&app, &self.bridge).await?;
            let mut ready = [0; READY.len()];
            worker
                .0
                .stdout
                .as_mut()
                .ok_or(FAILED)?
                .read_exact(&mut ready)
                .await
                .map_err(|_| FAILED)?;
            if ready != READY {
                return Err(FAILED.into());
            }
            worker.authenticated();
            Ok::<_, Error>(worker)
        };
        let launched = tokio::select! {
            result=tokio::time::timeout(workspace::VM_START, launch) => result
                .map_err(|_| Error::Invalid("Zeitlimit beim Starten von VS Code erreicht."))
                .and_then(|v|v),
            _=stage.changed() => { self.close(&app); return; },
        };
        let mut worker = match launched {
            Ok(worker) => worker,
            Err(error) => {
                eprintln!("VS Code worker could not start: {}", error.message());
                self.close(&app);
                return;
            }
        };
        // Checking the child must leave its lease pipe open.
        let _lease = worker.0.stdin.take();
        self.touch();
        self.stage.send_if_modified(|s| {
            if *s != Stage::Starting {
                return false;
            }
            *s = Stage::Ready;
            true
        });
        let mut permissions = app.permissions.subscribe();
        let mut clock = tokio::time::interval(Duration::from_secs(10));
        loop {
            if *stage.borrow_and_update() == Stage::Closed {
                break;
            }
            tokio::select! {
                _=worker.0.wait()=> break,
                _=stage.changed()=>(),
                _=permissions.changed() => {
                    if !self.current(&app) { break; }
                }
                _=clock.tick()=>{
                    if self.busy.load(Ordering::Relaxed)==0
                       && (now().max(0) as u64).saturating_sub(self.seen.load(Ordering::Relaxed)) > 180
                       || !self.current(&app) {
                        break;
                    }
                }
            }
        }
        self.close(&app);
    }
}

struct Visitor(Arc<Session>);
impl Visitor {
    fn new(editor: Arc<Session>) -> Self {
        editor.busy.fetch_add(1, Ordering::Relaxed);
        editor.touch();
        Self(editor)
    }
}
impl Drop for Visitor {
    fn drop(&mut self) {
        self.0.touch();
        self.0.busy.fetch_sub(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Editors(Mutex<HashMap<String, Arc<Session>>>);

pub fn api(app: &App, headers: &HeaderMap, input: &Request) -> Result<Value> {
    let store = app.store()?;
    let user = app.require(&store.db, headers)?;
    let owner = text(&user, "id");
    let chat = text(&input.variables, "id");
    let agent = chat::editable(&store.db, owner, chat)?;
    let mut editors = app.editors.0.lock().map_err(|_| Error::Internal)?;
    editors.retain(|_, session| *session.stage.borrow() != Stage::Closed);
    let active = editors.get(chat).filter(|session| session.owner == owner);
    let result = match input.query.as_str() {
        "editorSession" => active.map(|s| s.description()).unwrap_or_default(),
        "stopEditor" => {
            if let Some(session) = active.filter(|s| input.variables["session"] == s.bridge.nonce) {
                session.stage.send_replace(Stage::Closed);
            }
            json!(true)
        }
        "startEditor" => {
            if let Some(session) = active {
                json!({"session":session.description()})
            } else {
                if lifecycle::busy(&store.db, chat)? {
                    return Err("Diese Unterhaltung hat bereits eine laufende MicroVM.".into());
                }
                let grant = workspace::Grant::resolve(&store.db, &agent)?
                    .filter(workspace::Grant::guest)
                    .ok_or("Bitte unter /machine zuerst eine MicroVM auswählen.")?;
                let bridge = Bridge::new(chat, id()?, grant.uses_local_guest())?;
                let session = Arc::new(Session {
                    owner: owner.to_owned(),
                    cookie: accounts::cookie(headers),
                    chat: chat.to_owned(),
                    bridge,
                    grant,
                    stage: watch::channel(Stage::Starting).0,
                    busy: AtomicUsize::new(0),
                    seen: AtomicU64::new(now().max(0) as u64),
                });
                editors.insert(chat.to_owned(), session.clone());
                let result = json!({"session":session.description()});
                tokio::spawn(session.run(app.clone()));
                result
            }
        }
        _ => return Err(Error::Internal),
    };
    Ok(json!({input.query.as_str():result}))
}

fn session(app: &App, headers: &HeaderMap, chat: &str, id: &str) -> Result<Arc<Session>> {
    let store = app.store()?;
    let user = app.require(&store.db, headers)?;
    let owner = text(&user, "id");
    chat::editable(&store.db, owner, chat)?;
    let editor = app
        .editors
        .0
        .lock()
        .map_err(|_| Error::Internal)?
        .get(chat)
        .filter(|s| s.owner == owner && s.bridge.nonce == id)
        .cloned()
        .ok_or(FAILED)?;
    editor.grant.check(&store.db)?;
    editor.touch();
    Ok(editor)
}

pub async fn open(
    State(app): State<App>,
    Path((chat, id)): Path<(String, String)>,
    request: Incoming,
) -> Result<Response> {
    let session = session(&app, request.headers(), &chat, &id)?;
    if request.headers().contains_key(h::UPGRADE) {
        return forward(app, session, request).await;
    }
    let stage = *session.stage.borrow();
    match stage {
        Stage::Closed => Err(FAILED.into()),
        Stage::Starting => {
            // Loading from the same route avoids an open HTTP request while
            // the first machine prepares the editor and VM image.
            Ok(([(h::CACHE_CONTROL,"no-store")], Html(format!(
                "<meta charset=utf-8><title>VS Code</title><meta http-equiv=refresh content=2><p>VS Code wird gestartet …</p><a href='/#/chats/{}'>Zur Unterhaltung</a>",
                session.chat
            ))).into_response())
        }
        Stage::Ready => workbench(&app, &session, request.uri()).await,
    }
}

pub async fn resource(
    State(app): State<App>,
    Path((chat, id, path)): Path<(String, String, String)>,
    request: Incoming,
) -> Result<Response> {
    let session = session(&app, request.headers(), &chat, &id)?;
    if !request.headers().contains_key(h::UPGRADE) {
        if path == "workbench.js" {
            return Ok(super::assets(
                State(app),
                request.headers().clone(),
                Uri::from_static("/vscode/workbench.js"),
            )
            .await);
        }
        if path == "callback" {
            return Ok(super::assets(
                State(app),
                request.headers().clone(),
                Uri::from_static("/vscode/out/vs/code/browser/workbench/callback.html"),
            )
            .await);
        }
    }
    forward(app, session, request).await
}

async fn workbench(app: &App, editor: &Session, uri: &Uri) -> Result<Response> {
    let template = tokio::fs::read_to_string(app.root.join("vscode/workbench.html"))
        .await
        .map_err(|_| FAILED)?;
    let nonce = id()?;
    let prefix = &editor.bridge.prefix;
    let settings = json!({
        "prefix":prefix,"assets":"/vscode","directory":"/home/zentrale/project",
        "machineName":"Zentrale", "commit":"a717861c07586a53d83b80d742cd3f59b20a6273",
        "theme":if uri.query().is_some_and(|q|q.split('&').any(|p|p=="theme=light")) {"light"} else {"dark"},
        "remoteAuthority":format!("ssh-remote+{}", editor.bridge.nonce)
    }).to_string().replace('&',"&amp;").replace('"',"&quot;").replace('<',"&lt;").replace('>',"&gt;");
    let html = template
        .replace("{{CONFIGURATION}}", &settings)
        .replace("{{PREFIX}}", prefix)
        .replace("{{ASSETS}}", "/vscode")
        .replace("{{LANGUAGE}}", "en")
        .replace("{{LOADING}}", "Loading VS Code…")
        .replace("{{NLS_OVERRIDE}}", "")
        .replace("{{NONCE}}", &nonce);
    let policy = format!(
        "default-src 'self'; script-src 'self' 'unsafe-eval' blob: 'nonce-{nonce}'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' blob: data:; worker-src 'self' blob:; frame-src 'self' data: blob:; connect-src 'self'; frame-ancestors 'self'; object-src 'none'; base-uri 'none'"
    );
    Ok((
        [
            (h::CACHE_CONTROL, "no-store"),
            (h::CONTENT_SECURITY_POLICY, &policy),
        ],
        Html(html),
    )
        .into_response())
}

async fn forward(app: App, editor: Arc<Session>, mut request: Incoming) -> Result<Response> {
    let upgrade = request.headers().contains_key(h::UPGRADE);
    if (upgrade
        || !matches!(
            *request.method(),
            axum::http::Method::GET | axum::http::Method::HEAD
        ))
        && !app.same_origin(request.headers())
    {
        return Ok(Status::FORBIDDEN.into_response());
    }
    if *editor.stage.borrow() != Stage::Ready {
        return Ok(Status::SERVICE_UNAVAILABLE.into_response());
    }
    let visitor = Visitor::new(editor.clone());
    let mut stage = editor.stage.subscribe();
    let socket = UnixStream::connect(editor.bridge.path())
        .await
        .map_err(|_| "Der SSH-Kanal zur VS-Code-MicroVM ist geschlossen.")?;
    let (mut client, connection) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
        .await
        .map_err(|_| FAILED)?;
    {
        let mut stage = stage.clone();
        tokio::spawn(async move {
            if *stage.borrow_and_update() == Stage::Ready {
                tokio::select! { _=connection.with_upgrades()=>(), _=stage.changed()=>() }
            }
        });
    }
    let source = upgrade.then(|| hyper::upgrade::on(&mut request));
    for name in [
        h::COOKIE,
        h::AUTHORIZATION,
        h::PROXY_AUTHORIZATION,
        h::PROXY_AUTHENTICATE,
    ] {
        request.headers_mut().remove(name);
    }
    let mut reply = tokio::time::timeout(Duration::from_secs(25), client.send_request(request))
        .await
        .map_err(|_| "VS Code hat nicht rechtzeitig geantwortet.")?
        .map_err(|_| "VS Code hat den HTTP-Kanal geschlossen.")?;
    for name in [
        h::SET_COOKIE,
        h::HeaderName::from_static("service-worker-allowed"),
    ] {
        reply.headers_mut().remove(name);
    }
    reply
        .headers_mut()
        .insert(h::CACHE_CONTROL, h::HeaderValue::from_static("no-store"));
    if reply.status() == Status::SWITCHING_PROTOCOLS
        && let Some(source) = source
    {
        let target = hyper::upgrade::on(&mut reply);
        tokio::spawn(async move {
            let _visitor = visitor;
            if *stage.borrow_and_update() != Stage::Ready {
                return;
            }
            if let Ok((source, target)) = tokio::try_join!(source, target) {
                let (mut source, mut target) = (TokioIo::new(source), TokioIo::new(target));
                tokio::select! {
                    _=tokio::io::copy_bidirectional(&mut source,&mut target)=>(),
                    _=stage.changed()=>(),
                }
            }
        });
    }
    Ok(reply.map(axum::body::Body::new))
}
