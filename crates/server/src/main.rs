//! HTTP, live updates and the offline importer run in the same Rust executable.
mod accounts;
mod budget;
mod chat;
mod chatgpt;
mod container;
mod domainshare;
mod endpoint;
mod files;
mod git_providers;
mod goose;
mod identity;
mod lifecycle;
mod models;
mod oidc;
mod provider_login;
mod routes;
mod sdk;
mod targets;
mod temporary;
mod tools;
mod tor;
mod turns;
mod usage;
mod vpn;
use zentrale_engine::network::Network;
mod vm_terminal;
mod vm_worker;
mod workspace;
mod workspaces;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{
        ConnectInfo, DefaultBodyLimit, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, HeaderValue, StatusCode as Status, Uri, header as h},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env,
    io::Read,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, watch};
use zentrale_engine::{
    config,
    http::{self, Body},
    import::Import,
    storage::{Store, database},
};
use zeroize::Zeroizing;

type App = Arc<Service>;
type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
enum Error {
    Invalid(&'static str),
    InvalidDetail(String),
    MissingSshHostKey(String),
    ActionRequired(&'static str),
    Session,
    Internal,
    StorageBusy,
    EvidenceUnavailable,
}
impl From<&'static str> for Error {
    fn from(s: &'static str) -> Self {
        Self::Invalid(s)
    }
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        let code = e.sqlite_error_code();
        eprintln!("database operation failed: {code:?}");
        match code {
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
                Self::StorageBusy
            }
            _ => Self::Internal,
        }
    }
}
impl Error {
    fn message(&self) -> &'static str {
        match self {
            Self::Invalid(s) | Self::ActionRequired(s) => s,
            Self::InvalidDetail(_) => "Ungültige Eingabe.",
            Self::MissingSshHostKey(_) => {
                "SSH-Hostschlüssel fehlt. Trage ihn in known_hosts in der YAML-Konfiguration ein."
            }
            Self::Session => "Anmeldung erforderlich",
            Self::Internal => "Interner Fehler",
            Self::StorageBusy => "Der Speicher ist vorübergehend belegt.",
            Self::EvidenceUnavailable => {
                "Der Zertifikatsdienst für den TEE-Nachweis ist derzeit nicht erreichbar."
            }
        }
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let code = match self {
            Self::Session => Status::UNAUTHORIZED,
            Self::Invalid(_)
            | Self::InvalidDetail(_)
            | Self::MissingSshHostKey(_)
            | Self::ActionRequired(_) => Status::BAD_REQUEST,
            Self::Internal => Status::INTERNAL_SERVER_ERROR,
            Self::StorageBusy | Self::EvidenceUnavailable => Status::SERVICE_UNAVAILABLE,
        };
        let message = match &self {
            Self::InvalidDetail(detail) => detail,
            _ => self.message(),
        };
        (code, Json(json!({"message":message}))).into_response()
    }
}
fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
// A command and all descendants can use the assigned local proxy, even
// when a child invokes curl without any special command-line options.
fn local_proxy(
    cmd: &mut tokio::process::Command,
    socket: &std::path::Path,
    auth: &str,
) -> std::io::Result<()> {
    zentrale_worker::egress::Egress::UnixOnly.enforce(cmd.as_std_mut())?;
    let url = format!("socks5h://{auth}localhost{}", socket.display());
    for name in [
        "no_proxy",
        "NO_PROXY",
        "http_proxy",
        "HTTP_PROXY",
        "https_proxy",
        "HTTPS_PROXY",
        "ftp_proxy",
        "FTP_PROXY",
    ] {
        cmd.env_remove(name);
    }
    cmd.env("ALL_PROXY", &url).env("all_proxy", url);
    Ok(())
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut data = [0; N];
    getrandom::fill(&mut data).map_err(|_| Error::Internal)?;
    Ok(data)
}
fn id() -> Result<String> {
    Ok(format!("{:032x}", u128::from_ne_bytes(random()?)))
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
fn timestamp(db: &Connection) -> Result<String> {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Internal)?;
    Ok(db.query_row(
        "SELECT strftime('%Y-%m-%d %H:%M:%S',?,'unixepoch') || printf('.%09d+00:00',?)",
        params![time.as_secs() as i64, time.subsec_nanos()],
        |row| row.get(0),
    )?)
}
fn iso(at: &str) -> String {
    at.replace(' ', "T").replace("+00:00", "Z")
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Request {
    query: String,
    #[serde(default)]
    variables: Value,
}
struct Service {
    store: Mutex<Store>,
    database: PathBuf,
    key: Zeroizing<[u8; 32]>,
    auth: accounts::Limiter,
    oidc: Option<oidc::Provider>,
    provider_logins: provider_login::Logins,
    chatgpt: chatgpt::Connections,
    root: PathBuf,
    collateral: PathBuf,
    origins: Origins,
    changed: watch::Sender<()>,
    permissions: watch::Sender<()>,
    cleanup: tokio::sync::Notify,
    live: broadcast::Sender<(String, String)>,
    turns: turns::Runner,
}
impl Service {
    fn store(&self) -> Result<std::sync::MutexGuard<'_, Store>> {
        self.store.lock().map_err(|_| Error::Internal)
    }
    fn reader(&self) -> Result<Connection> {
        let db = Connection::open_with_flags(
            &self.database,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(db)
    }
    fn read_snapshot(&self) -> Result<Connection> {
        let db = self.reader()?;
        db.execute_batch("BEGIN")?;
        Ok(db)
    }
    fn require(&self, db: &Connection, headers: &HeaderMap) -> Result<Value> {
        let user = self
            .account(db, &accounts::cookie(headers))?
            .ok_or(Error::Session)?;
        if headers
            .get("x-zentrale-account")
            .is_some_and(|id| id != text(&user, "id"))
        {
            return Err(Error::Session);
        }
        Ok(user)
    }
    fn issuer(&self) -> &str {
        self.oidc.as_ref().map_or("", |o| o.issuer())
    }
    fn same_origin(&self, headers: &HeaderMap) -> bool {
        self.origins.accepts(headers)
    }
}

const LOOPBACK: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];

struct Origins {
    allowed: Vec<String>,
    secure: bool,
}

impl Origins {
    fn new(uri: &Uri) -> database::Result<Self> {
        let secure = uri.scheme_str() == Some("https");
        let local = uri.scheme_str() == Some("http")
            && uri.host().is_some_and(|host| LOOPBACK.contains(&host));
        if uri.authority().is_none_or(|a| a.as_str().contains('@'))
            || uri.path() != "/"
            || uri.query().is_some()
            || !(secure || local)
        {
            return Err(
                "set ZENTRALE_ORIGIN to the external HTTPS origin without a trailing slash".into(),
            );
        }
        let allowed = if local {
            let port = match uri.port_u16() {
                Some(port) if port != 80 => format!(":{port}"),
                _ => String::new(),
            };
            LOOPBACK
                .iter()
                .map(|host| format!("http://{host}{port}"))
                .collect()
        } else {
            vec![uri.to_string().trim_end_matches('/').to_owned()]
        };
        Ok(Self { allowed, secure })
    }

    fn accepts(&self, headers: &HeaderMap) -> bool {
        let Some(origin) = headers.get(h::ORIGIN).and_then(|v| v.to_str().ok()) else {
            return false;
        };
        let Some((_, authority)) = origin.split_once("://") else {
            return false;
        };
        headers.get(h::HOST).is_some_and(|host| host == authority)
            && self.allowed.iter().any(|allowed| allowed == origin)
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| Error::Internal)?
}

async fn api(
    State(app): State<App>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<Request>,
) -> Result<Response> {
    if !app.same_origin(&headers) {
        return Ok(Status::FORBIDDEN.into_response());
    }
    if req.query == "beginProviderLogin" {
        return provider_login::begin(&app, &headers, &req.variables);
    }
    if req.query == "beginChatGptLogin" {
        return chatgpt::begin(&app, &headers, &req.variables);
    }
    if req.query == "finishProviderLogin" {
        return Ok(
            Json(provider_login::finish(&app, &headers, &req.variables).await?).into_response(),
        );
    }
    let token = accounts::cookie(&headers);
    if matches!(req.query.as_str(), "setup" | "login" | "logout") {
        return blocking(move || app.authenticate(peer.ip(), &token, req)).await;
    }
    if matches!(req.query.as_str(), "refreshModels" | "testProvider") {
        return Ok(Json(models::refresh(&app, headers, req).await?).into_response());
    }
    if matches!(
        req.query.as_str(),
        "status" | "usageReport" | "myUsageReport" | "usageSummary"
    ) {
        let data = blocking(move || {
            let db = app.read_snapshot()?;
            if req.query == "status" {
                let setup = app.oidc.is_none() && !db.query_row("SELECT EXISTS(SELECT 1 FROM users)", [], |r| r.get::<_, bool>(0))?;
                let user = app.account(&db, &token)?;
                return Ok(json!({"status":{"needsSetup":setup,"oidc":app.oidc.is_some(),"authenticated":user.is_some(),"user":user}}));
            }
            let user = app.require(&db, &headers)?;
            chat::read(&db, &user, &req)?.ok_or(Error::Internal)
        })
        .await?;
        return Ok(Json(data).into_response());
    }
    if matches!(req.query.as_str(), "vpnSettings" | "configureVpn") {
        return Ok(Json(vpn::manage(&app, headers, req).await?).into_response());
    }
    if matches!(
        req.query.as_str(),
        "domainShares" | "saveDomainShare" | "deleteDomainShare" | "testDomainShare"
    ) {
        return Ok(Json(domainshare::manage(&app, &headers, &req).await?).into_response());
    }
    if matches!(req.query.as_str(), "testMachine" | "testPool") {
        let pool = req.query == "testPool";
        let peers = {
            let store = app.store()?;
            let user = app.require(&store.db, &headers)?;
            targets::probes(
                &store.db,
                &user,
                if pool { "pool" } else { "machine" },
                text(&req.variables, "id"),
            )?
        };
        let mut results = Vec::new();
        for peer in peers {
            results.push(workspace::probe(&app, &peer, pool).await);
        }
        app.require(&app.store()?.db, &headers)?;
        return Ok(Json(if pool {
            json!({"testPool":{"machines":results}})
        } else {
            json!({"testMachine":results[0]})
        })
        .into_response());
    }
    if matches!(req.query.as_str(), "workspaceUsage" | "clearWorkspace") {
        return Ok(Json(workspaces::handle(&app, &headers, &req).await?).into_response());
    }
    if req.query == "workspaceSizes" {
        return Ok(Json(workspaces::sizes(&app, &headers, &req.variables).await?).into_response());
    }
    if req.query == "attachGitRepository" {
        return Ok(
            Json(git_providers::attach(&app, &headers, &req.variables).await?).into_response(),
        );
    }
    if req.query == "setConversationRepository"
        && git_providers::detach(&app, &headers, &req.variables).await?
    {
        return Ok(Json(json!({"setConversationRepository":true})).into_response());
    }
    if req.query == "gitRepositories" {
        return Ok(
            Json(git_providers::repositories(&app, &headers, &req.variables).await?)
                .into_response(),
        );
    }
    if matches!(
        req.query.as_str(),
        "configureGitConnection" | "disconnectGitConnection"
    ) {
        return Ok(Json(git_providers::manage(&app, &headers, &req).await?).into_response());
    }
    let data=blocking({
        let app=app.clone();
        move ||{
            let mut store=app.store()?;
            let user=app.require(&store.db,&headers)?;
            if matches!(req.query.as_str(),"personalProviders"|"savePersonalProvider"){
                let owner=text(&user,"id");
                let config=&app.turns.config;
                let data=if req.query=="personalProviders"{
                    json!({"personalProviders":endpoint::personal::list(config,&mut store,owner)?,
                        "connections":config.display(Some(owner))})
                }else{
                    json!({"savePersonalProvider":endpoint::personal::save(config,&mut store,owner,&req.variables)?})
                };
                return Ok(data)
            }
            if matches!(req.query.as_str(),"smaugSettings"|"saveSmaugSettings") {
                chat::admin(&user)?;
                let answer = if req.query=="saveSmaugSettings" {
                    let answer = tools::batch_rewrite::configure(&mut store, &req.variables)?;
                    app.permissions.send_replace(());
                    answer
                } else {
                    tools::batch_rewrite::display(&store.db)?
                };
                return Ok(json!({req.query:answer}));
            }
            if req.query=="gitConnections" {
                let rows=git_providers::list(&store.db,&user,req.variables["global"].as_bool())?;
                return Ok(json!({"gitConnections":rows}));
            }
            if req.query=="agentWorkspaces" {
                return Ok(json!({"agentWorkspaces":workspaces::list(&store.db,text(&user,"id"))?}))
            }
            if matches!(req.query.as_str(),"webSettings"|"saveWebSettings") {
                chat::admin(&user)?;
                let data=if req.query=="webSettings"{
                    tools::search::display(&store.db, req.variables["includeProviders"] == true)?
                }else{tools::search::save(&mut store,&req.variables)?};
                return Ok(json!({req.query:data}))
            }
            if matches!(req.query.as_str(),"modelServer"|"saveModelServer"){
                let owner=if req.variables["personal"]==true{
                    Some(text(&user,"id"))
                }else{
                    chat::admin(&user)?;
                    None
                };
                let data=if req.query=="modelServer"{app.turns.config.display(owner)}else{
                    let result=app.turns.config.update(&mut store,owner,&req.variables)?;
                    app.permissions.send_replace(());
                    app.changed.send_replace(());
                    result
                };
                return Ok(json!({req.query:data}))
            }
            if let Some(data)=chat::read(&store.db,&user,&req)?{return Ok(data)}
            let deleted=req.query=="deleteConversation";
            let permissions=deleted||matches!(req.query.as_str(),"setModelPresetPolicy"|"saveUser"|"setHumanizer"|"setTargetGrants"|"trustHostKey"|"deleteSSHKey"|"saveMachine"|"savePool"|"saveMachineConfiguration"|"savePoolConfiguration"|"deleteResource");
            let (data, jobs)=chat::write(&mut store,&user,req,&app.turns,app.issuer())?;
            // Signal the runners in write order, including when a client disconnects.
            for (agent, interrupt) in jobs {
                turns::wake(app.clone(), agent, interrupt);
            }
            drop(store);
            if permissions{app.permissions.send_replace(());}
            if deleted{app.cleanup.notify_one();}
            app.changed.send_replace(());
            Ok(data)
        }
    }).await?;
    Ok(Json(data).into_response())
}

async fn events(
    State(app): State<App>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    if !app.same_origin(&headers) {
        return Ok(Status::FORBIDDEN.into_response());
    }
    let token = accounts::cookie(&headers);
    let account = blocking({
        let (app, token) = (app.clone(), token.clone());
        move || {
            app.account(&app.read_snapshot()?, &token)?
                .ok_or(Error::Session)
        }
    })
    .await?;
    Ok(ws
        .max_message_size(256 * 1024)
        .max_frame_size(256 * 1024)
        .on_upgrade(move |socket| async move {
            let _ = listen(app, socket, token, account).await;
        }))
}

async fn send(socket: &mut WebSocket, body: String) -> Result<()> {
    tokio::time::timeout(
        Duration::from_secs(10),
        socket.send(Message::Text(body.into())),
    )
    .await
    .map_err(|_| Error::Session)?
    .map_err(|_| Error::Session)
}

async fn pool_test(
    State(app): State<App>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    if !app.same_origin(&headers) {
        return Ok(Status::FORBIDDEN.into_response());
    }
    let peers = {
        let store = app.store()?;
        let user = app.require(&store.db, &headers)?;
        targets::probes(&store.db, &user, "pool", &id)
    };
    Ok(ws
        .max_message_size(1024)
        .max_frame_size(1024)
        .on_upgrade(move |mut socket| async move {
            let check = async {
                let peers = match peers {
                    Ok(peers) => peers,
                    Err(error) => {
                        return send(&mut socket, json!({"error":error.message()}).to_string())
                            .await;
                    }
                };
                let members: Vec<_> = peers
                    .iter()
                    .map(|p| chat::project(p, "name host"))
                    .collect();
                send(&mut socket, json!({"members":members}).to_string()).await?;
                for (index, peer) in peers.iter().enumerate() {
                    send(&mut socket, json!({"index":index}).to_string()).await?;
                    let result = tokio::select! {
                        biased;
                        _ = socket.recv() => return Ok(()),
                        result = workspace::probe(&app, peer, true) => result,
                    };
                    app.require(&app.store()?.db, &headers)?;
                    send(
                        &mut socket,
                        json!({"index":index,"result":result}).to_string(),
                    )
                    .await?;
                }
                Ok(())
            };
            let _ = check.await;
        }))
}

async fn listen(app: App, mut socket: WebSocket, token: String, account: Value) -> Result<()> {
    let mut queries = HashMap::<String, Request>::new();
    let mut changes = app.changed.subscribe();
    let mut live = app.live.subscribe();
    // Keep the connection and schema cache for the lifetime of the socket.
    // Only the work for one frame batch holds a WAL snapshot.
    let mut reader = blocking({
        let app = app.clone();
        move || app.reader()
    })
    .await?;
    let mut heartbeat = tokio::time::interval(Duration::from_secs(20));
    loop {
        let mut stream = None;
        let mut only = None;
        tokio::select! {
            result=changes.changed()=>if result.is_err(){break},
            _=heartbeat.tick()=>{only=Some(String::new()); socket.send(Message::Ping(Bytes::new())).await.map_err(|_|Error::Session)?;}
            event=live.recv()=>match event{
                Ok((id,body)) if queries.values().any(|q|q.query=="conversation"&&q.variables["id"]==id)=>stream=Some((id,body)),
                Ok(_)=>continue,
                Err(_)=>break
            },
            message=socket.recv()=>match message{
                Some(Ok(Message::Text(raw)))=>{
                    let Ok(frame)=serde_json::from_str::<Value>(&raw) else {break};
                    let key=text(&frame,"requestId").to_string();
                    if !config::valid_id(&key){break}
                    match text(&frame,"type"){
                        "unsubscribe"=>{queries.remove(&key);continue}
                        "subscribe" if queries.len()<8 || queries.contains_key(&key)=>{
                            let Ok(req)=serde_json::from_value(frame) else{break};
                            queries.insert(key.clone(),req);
                            only=Some(key);
                        }
                        _=>break,
                    }
                }
                Some(Ok(Message::Ping(_)|Message::Pong(_)))=>continue,
                _=>break,
            }
        }
        let work: Vec<_> = queries
            .iter()
            .filter(|(k, _)| only.as_ref().is_none_or(|id| id == *k))
            .map(|(k, r)| (k.clone(), r.clone()))
            .collect();
        let (connection, frames) = blocking({
            let (app, token, id) = (app.clone(), token.clone(), account["id"].clone());
            move || {
                let db = reader.transaction()?;
                let user = app.account(&db, &token)?.filter(|u| u["id"] == id).ok_or(Error::Session)?;
                let frames = if let Some((id, body)) = stream {
                    chat::access(&db, text(&user, "id"), &id)?;
                    vec![body]
                } else {
                    work.into_iter().map(|(key, q)| {
                        let result = match chat::read(&db, &user, &q) {
                            Ok(Some(v)) => json!({"data":v}),
                            other => json!({"errors":[{"message":other.err().unwrap_or(Error::Invalid("Unbekannte Abfrage")).message()}]})
                        };
                        json!({"type":"query_result","requestId":key,"result":result}).to_string()
                    }).collect()
                };
                drop(db);
                Ok((reader, frames))
            }
        }).await?;
        reader = connection;
        for body in frames {
            send(&mut socket, body).await?
        }
    }
    Ok(())
}

async fn assets(State(app): State<App>, headers: HeaderMap, uri: Uri) -> Response {
    let route = uri.path();
    if route == "/healthz" {
        return Status::NO_CONTENT.into_response();
    }
    if route == "/classic/" || route == "/classic" {
        return Redirect::permanent("/").into_response();
    }
    if !matches!(
        route,
        "/" | "/index.html"
            | "/manifest.webmanifest"
            | "/pwa-sw.js"
            | "/oauth/callback"
            | "/app"
            | "/terminal.js"
            | "/office-runtime.js"
            | "/pool-editor.js"
    ) && ![
        "/app/",
        "/icons/",
        "/pdfjs/",
        "/office/",
        "/assets/",
        "/licenses/",
    ]
    .iter()
    .any(|p| route.starts_with(p))
    {
        return Status::NOT_FOUND.into_response();
    }
    let get = |key| {
        headers
            .get(key)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    };
    let (kind, asset) = http::route(&app.root, route, get(h::HOST), get(h::ACCEPT_ENCODING));
    match kind {
        Body::Redirect => return Redirect::permanent("/app/").into_response(),
        Body::Invalid | Body::Missing => return Status::NOT_FOUND.into_response(),
        _ => {}
    }
    if kind == Body::Entry && app.oidc.is_some() && accounts::cookie(&headers).is_empty() {
        return (
            [(h::CACHE_CONTROL, "no-store")],
            Redirect::to("/auth/oidc/start"),
        )
            .into_response();
    }
    let mime = if !asset.mime.is_empty() {
        asset.mime
    } else {
        match route.rsplit('.').next().unwrap_or_default() {
            "wasm" => "application/wasm",
            "css" => "text/css",
            "js" | "mjs" => "text/javascript",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "json" => "application/json",
            "woff2" => "font/woff2",
            "ttf" => "font/ttf",
            _ if kind == Body::Entry || route.ends_with(".html") => "text/html; charset=utf-8",
            _ => "application/octet-stream",
        }
    };
    let path = if matches!(kind, Body::Gzip | Body::Brotli | Body::Inflate) {
        let mut path = asset.path.into_os_string();
        path.push(if kind == Body::Brotli { ".br" } else { ".gz" });
        PathBuf::from(path)
    } else {
        asset.path
    };
    let Ok(data) = tokio::fs::read(path).await else {
        return Status::NOT_FOUND.into_response();
    };
    let data = if kind == Body::Inflate {
        let mut plain = Vec::new();
        if flate2::read::GzDecoder::new(&data[..])
            .read_to_end(&mut plain)
            .is_err()
        {
            return Status::INTERNAL_SERVER_ERROR.into_response();
        }
        plain
    } else {
        data
    };
    let mut res = (
        [
            (h::CONTENT_TYPE, mime),
            (h::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (
                h::CACHE_CONTROL,
                if asset.cache.is_empty() {
                    "no-cache"
                } else {
                    asset.cache
                },
            ),
        ],
        data,
    )
        .into_response();
    if !asset.policy.is_empty() {
        res.headers_mut()
            .insert(h::CONTENT_SECURITY_POLICY, asset.policy.parse().unwrap());
    }
    // The sandboxed editor fetches its public runtime assets from an opaque origin.
    if asset.office && !route.ends_with(".html") {
        res.headers_mut()
            .insert(h::ACCESS_CONTROL_ALLOW_ORIGIN, "*".parse().unwrap());
    }
    if asset.vary {
        res.headers_mut()
            .insert(h::VARY, h::ACCEPT_ENCODING.as_str().parse().unwrap());
    }
    if matches!(kind, Body::Gzip | Body::Brotli) {
        res.headers_mut().insert(
            h::CONTENT_ENCODING,
            HeaderValue::from_static(if kind == Body::Brotli { "br" } else { "gzip" }),
        );
    }
    res
}

fn main() -> database::Result<()> {
    match env::args().nth(1).as_deref() {
        Some("-git-ssh") => goose::git_ssh(),
        Some("-container") => container::start(),
        Some("-vpn-start") => Ok(container::vpn_start()?),
        Some("-vpn-control") => Ok(container::vpn_control()?),
        _ => serve(),
    }
}

#[tokio::main]
async fn serve() -> database::Result<()> {
    if env::args().skip(1).eq(["-vm-worker-v2"]) {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        let mut hangup = signal(SignalKind::hangup())?;
        tokio::select! {
            result = vm_worker::serve() => result.map_err(|e| e.message())?,
            _ = terminate.recv() => (),
            _ = hangup.recv() => (),
        }
        return Ok(());
    }
    if env::args().skip(1).eq(["-vm-worker-version"]) {
        println!("{}", vm_worker::VERSION);
        return Ok(());
    }
    if env::args().skip(1).eq(["-check-tor"]) {
        let proxy = tor::Tor::default();
        proxy
            .bind(&mut tokio::process::Command::new("curl"))
            .await?;
        println!("Tor SOCKS socket ready");
        return Ok(());
    }
    if env::args().skip(1).eq(["-check-goose"]) {
        goose::check().await.map_err(|e| e.message())?;
        println!("Goose and MCP ready");
        return Ok(());
    }
    let mut db = "zentrale.sqlite".to_owned();
    let mut root = "frontend/dist".to_owned();
    let mut addr = "127.0.0.1:8080".to_owned();
    let mut from = None;
    let mut compact = false;
    let mut args = env::args().skip(1);
    while let Some(flag) = args.next() {
        if flag == "-compact-import" {
            compact = true;
            continue;
        }
        let value = args.next().ok_or("missing argument")?;
        match flag.as_str() {
            "-db" => db = value,
            "-frontend" => root = value,
            "-addr" => addr = value,
            "-migrate-from" => from = Some(value),
            _ => return Err(format!("unknown option {flag}").into()),
        }
    }
    if let Some(source) = from {
        let report = Import::begin(&source, &db, &id().map_err(|_| "randomness unavailable")?)?
            .run(compact)?;
        println!("{report}");
        return Ok(());
    }
    if compact {
        return Err("-compact-import requires -migrate-from".into());
    }
    let root = PathBuf::from(root).canonicalize()?;
    if !root.join("app/index.html").is_file() {
        return Err("GPUI assets missing".into());
    }
    let path = std::path::absolute(db)?;
    if path.starts_with(&root) {
        return Err("database must be outside the web root".into());
    }
    let origin = env::var("ZENTRALE_ORIGIN").unwrap_or_else(|_| format!("http://{addr}"));
    let uri = origin.parse::<Uri>()?;
    let origins = Origins::new(&uri)?;
    let mut store = Store::new(database::prepare(&path)?, &path, false)?;
    let oidc = oidc::Provider::configured(origin.trim_end_matches('/'))?;
    accounts::bootstrap(&store.db, oidc.as_ref().map_or("", oidc::Provider::issuer))?;
    git_providers::activate(&mut store)?;
    let key = Zeroizing::new(
        store
            .signing_key()?
            .try_into()
            .map_err(|_| "invalid session key")?,
    );
    let turns = turns::Runner::new(&mut store)?;
    let app = Arc::new(Service {
        store: Mutex::new(store),
        database: path.clone(),
        key,
        auth: Default::default(),
        oidc,
        provider_logins: Default::default(),
        chatgpt: Default::default(),
        root,
        collateral: path.with_extension("collateral.sqlite"),
        origins,
        changed: watch::channel(()).0,
        permissions: watch::channel(()).0,
        cleanup: Default::default(),
        live: broadcast::channel(128).0,
        turns,
    });
    let router = Router::new()
        .route("/api", post(api))
        .route("/events", get(events))
        .route("/pool-test/{id}", get(pool_test))
        .route("/auth/oidc/start", get(oidc::start))
        .route(oidc::CALLBACK, get(oidc::callback))
        .route(provider_login::CALLBACK, get(provider_login::callback))
        .route(provider_login::RETURN, get(provider_login::returned))
        .route(chatgpt::PAIR, post(chatgpt::pair))
        .route(
            "/terminal/chat/{id}",
            get(vm_terminal::connect).post(vm_terminal::diagnose),
        )
        .route("/private-chat", get(temporary::connect))
        .route("/side/{agent}", get(temporary::connect))
        .fallback(get(assets))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .merge(files::routes())
        .with_state(app.clone());
    // Returning from main drops the runtime, including outstanding
    // WebSockets, per-turn children and their private tmpfs profiles.
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    lifecycle::expire(&app).await.map_err(|e| e.message())?;
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    eprintln!("Zentrale listening on {}", listener.local_addr()?);
    turns::recover(app.clone())?;
    if env::var("ZENTRALE_MANAGE_VPN").as_deref() == Ok("1") {
        tokio::spawn(vpn::maintain(app.clone()));
    }
    tokio::spawn(lifecycle::maintenance(app.clone()));
    tokio::spawn(lifecycle::cleanup_deleted(app));
    let server = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    );
    tokio::select! {
        result = server => result?,
        _ = terminate.recv() => (),
        _ = interrupt.recv() => (),
    }
    Ok(())
}

#[test]
fn local_aliases_still_require_the_same_host_and_port() {
    let local = Origins::new(&"http://127.0.0.1:8080".parse().unwrap()).unwrap();
    let public = Origins::new(&"https://chat.example".parse().unwrap()).unwrap();
    assert!(Origins::new(&"http://other.test:8080".parse().unwrap()).is_err());
    let accepts = |allowed: &Origins, host: &str, origin: &str| {
        let mut headers = HeaderMap::new();
        headers.insert(h::HOST, host.parse().unwrap());
        headers.insert(h::ORIGIN, origin.parse().unwrap());
        allowed.accepts(&headers)
    };
    for host in LOOPBACK {
        let authority = format!("{host}:8080");
        assert!(accepts(&local, &authority, &format!("http://{authority}")));
    }
    assert!(!accepts(&local, "127.0.0.1:8080", "http://localhost:8080"));
    assert!(!accepts(&local, "localhost:8081", "http://localhost:8081"));
    assert!(!accepts(
        &local,
        "other.test:8080",
        "http://other.test:8080"
    ));
    assert!(!accepts(&local, "localhost:8080", "null"));
    assert!(!local.accepts(&HeaderMap::new()));
    assert!(accepts(&public, "chat.example", "https://chat.example"));
    assert!(!accepts(&public, "localhost", "http://localhost"));
    assert!(!accepts(&public, "chat.example", "http://chat.example"));
}
