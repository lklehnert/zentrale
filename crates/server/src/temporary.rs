//! One socket owns its complete state and the in-flight model request.
//! On disconnect the future and transport are dropped together. There are
//! no durable receipts, background jobs, account memories or transcript writes.
use super::*;
use axum::extract::ws::CloseFrame;
use base64ct::{Base64, Encoding};
use std::{collections::HashSet, pin::Pin};
use tokio::{sync::mpsc, time::Instant};
use turns::{Completion, Update};
use zentrale_engine::{attachments, effort, receipt, seed};

struct Access {
    endpoint: Arc<endpoint::Endpoint>,
    token: String,
    account: String,
    source: Option<String>,
    target: String,
}
impl Access {
    fn check(&self, app: &Service, db: &Connection) -> Result<Option<Value>> {
        let user = app
            .account(db, &self.token)?
            .filter(|u| u["id"] == self.account)
            .ok_or(Error::Session)?;
        if !app.turns.config.active(&self.endpoint) {
            return Err(Error::Session);
        }
        app.turns.account_allowed(&user)?;
        // These sockets deliberately have no persistent usage ledger.
        if user["monthlyTokenLimit"].as_i64().unwrap_or_default() > 0
            || user["monthlyCostLimit"].as_f64().unwrap_or_default() > 0.
        {
            return Err("Temporäre Sitzungen können kein Monatslimit abrechnen.".into());
        }
        let Some(agent) = &self.source else {
            return Ok(None);
        };
        let a = chat::editable(db, &self.account, agent)?;
        app.turns.allowed(db, &user, &a)?;
        if a["providerId"] != self.endpoint.provider
            || a["nativeEndpoint"] != self.endpoint.destination()
        {
            return Err(Error::Session);
        }
        Ok(Some(a))
    }
    async fn validate(self: &Arc<Self>, app: &App, network: Network, model: &str) -> Result<()> {
        let (app, a, model) = (app.clone(), self.clone(), model.to_owned());
        blocking(move || {
            let state = app.store()?;
            let chat = a.check(&app, &state.db)?;
            let valid = match chat {
                Some(agent) => {
                    Network::read(&agent, "requireVpn")? == network && agent["modelId"] == model
                }
                None => {
                    let default = models::selected(&state.db, models::PRIVATE)?;
                    !text(&default, "modelId").is_empty()
                        && (network == Network::Tor
                            || network == Network::Vpn && app.turns.routes.vpn.route().is_some())
                        && models::available(
                            &state.db,
                            &json!({
                                "modelId":model,
                                "providerId":a.endpoint.provider,
                                "nativeEndpoint":a.endpoint.destination()
                            }),
                            Some(&a.account),
                        )
                        .is_ok()
                }
            };
            if !valid {
                return Err(Error::Session);
            }
            Ok(())
        })
        .await
    }
}

pub async fn connect(
    State(app): State<App>,
    headers: HeaderMap,
    uri: Uri,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    if !app.same_origin(&headers) {
        return Ok(Status::FORBIDDEN.into_response());
    }
    let source = uri.path().strip_prefix("/side/").map(str::to_string);
    let query = uri.query().unwrap_or_default();
    let (query, choose) = match query.strip_suffix("&choice=1") {
        Some(query) if source.is_none() => (query, true),
        _ => (query, false),
    };
    let (network, target) = query.split_once("&target=").unwrap_or((query, ""));
    let private_network = match network {
        "" | "network=vpn" => Network::Vpn,
        "network=tor" if source.is_none() => Network::Tor,
        _ => return Err("Ungültige Verbindung".into()),
    };
    if !target.is_empty()
        && (source.is_some()
            || !target.split_once(':').is_some_and(|(kind, id)| {
                matches!(kind, "machine" | "pool") && config::valid_id(id)
            }))
    {
        return Err("Ungültige Fernmaschine.".into());
    }
    let target = target.to_owned();
    let private = source.is_none();
    let start = Start {
        headers,
        source,
        target,
        network: private_network,
    };
    let prepared = if choose {
        let store = app.store()?;
        app.require(&store.db, &start.headers)?;
        None
    } else {
        Some(start.clone().prepare(&app, None).await?)
    };
    let frame_limit = 400_000
        + if private {
            (attachments::MAX_FILE as usize).div_ceil(3) * 4
        } else {
            0
        };
    Ok(ws
        .max_message_size(frame_limit)
        .max_frame_size(frame_limit)
        .on_upgrade(move |mut socket| async move {
            let prepared = match prepared {
                Some(ready) => Ok(ready),
                None => match pick_model(&mut socket).await {
                    Ok(choice) => start.prepare(&app, Some(choice)).await,
                    Err(error) => Err(error),
                },
            };
            let (code, reason) = match prepared {
                Ok((access, mut chat)) => {
                    let result = run_chat(&app, &access, &mut chat, &mut socket).await;
                    match result {
                        Err(Error::Session) => (4401, "expired"),
                        Err(_) => (4403, "closed"),
                        Ok(done) => done,
                    }
                }
                Err(Error::Session) => (4401, "expired"),
                Err(_) => (4403, "model"),
            };
            let _ = socket
                .send(Message::Close(Some(CloseFrame {
                    code,
                    reason: reason.into(),
                })))
                .await;
        }))
}

#[derive(Clone)]
struct Start {
    headers: HeaderMap,
    source: Option<String>,
    target: String,
    network: Network,
}

impl Start {
    async fn prepare(self, app: &App, requested: Option<Value>) -> Result<(Arc<Access>, Session)> {
        let app = app.clone();
        let Self {
            headers,
            source,
            target,
            network,
        } = self;
        blocking(move || {
            let store = app.store()?;
            let user = app.require(&store.db, &headers)?;
            let owner = text(&user, "id");
            let private_choice = if source.is_none() {
                Some(models::private_choice(
                    &store.db,
                    owner,
                    requested.as_ref(),
                )?)
            } else {
                None
            };
            let endpoint = if let Some(id) = &source {
                let agent = chat::editable(&store.db, text(&user, "id"), id)?;
                app.turns.config.resolve(
                    text(&agent, "providerId"),
                    text(&agent, "nativeEndpoint"),
                    Some(owner),
                )?
            } else if let Some(choice) = &private_choice
                && !text(choice, "modelId").is_empty()
            {
                app.turns.config.resolve(
                    text(choice, "providerId"),
                    text(choice, "nativeEndpoint"),
                    Some(owner),
                )?
            } else {
                app.turns.config.current()
            };
            let access = Arc::new(Access {
                endpoint,
                token: accounts::cookie(&headers),
                account: text(&user, "id").into(),
                source,
                target,
            });
            let agent = access.check(&app, &store.db)?;
            let mut chat = if let Some(agent) = agent {
                let raw: String = store.db.query_row(
                    zentrale_engine::conversations::SEED,
                    [text(&agent, "id"), ""],
                    |r| r.get(0),
                )?;
                let history = seed::side(&raw, 24 * 1024).ok_or(Error::Internal)?;
                let details = models::current(&store.db, &agent)?;
                Session::new(
                    &models::supported(&details["main"]),
                    text(&agent, "modelId"),
                    text(&agent, "reasoningLevel"),
                    history,
                    Network::read(&agent, "requireVpn")?,
                    false,
                )
            } else {
                let choice = private_choice.ok_or(Error::Internal)?;
                Session::new(
                    &models::supported(&choice),
                    text(&choice, "modelId"),
                    text(&choice, "reasoningLevel"),
                    vec![],
                    network,
                    true,
                )
            };
            chat.model_name =
                models::response_name(&store.db, &access.endpoint.provider, &chat.model)?;
            Ok((access, chat))
        })
        .await
    }
}

async fn pick_model(socket: &mut WebSocket) -> Result<Value> {
    const MODEL_REQUIRED: &str = "Für den privaten Chat ein freigegebenes Modell auswählen.";
    let frame = tokio::time::timeout(Duration::from_secs(8), socket.recv())
        .await
        .ok()
        .flatten();
    let Some(Ok(Message::Text(data))) = frame else {
        return Err(MODEL_REQUIRED.into());
    };
    if data.len() > 4096 {
        return Err(MODEL_REQUIRED.into());
    }
    let mut data: Value = serde_json::from_str(&data).map_err(|_| MODEL_REQUIRED)?;
    if data["type"] != "model" || !data["choice"].is_object() {
        return Err(MODEL_REQUIRED.into());
    }
    Ok(data["choice"].take())
}

async fn run_chat(
    app: &App,
    access: &Arc<Access>,
    chat: &mut Session,
    socket: &mut WebSocket,
) -> Result<(u16, &'static str)> {
    if chat.model.is_empty() {
        return Ok((4403, "unconfigured"));
    }
    if chat.private && !zentrale_worker::swap_disabled() {
        return Ok((4403, "swap"));
    }
    if chat.network == Network::Tor && !tor::Tor::supports(&access.endpoint) {
        return Ok((4403, "tor"));
    }
    if chat.network == Network::Vpn
        && (app.turns.routes.vpn.route().is_none() || !vpn::available(chat.private).await)
    {
        return Ok((4403, "vpn"));
    }
    let machine = chat.private.then(|| {
        Arc::new(workspace::PrivateWorkspace::new(
            &access.account,
            &access.target,
        ))
    });
    chat.listen(app, access, socket, machine).await
}

struct Session {
    model: String,
    model_name: String,
    effort: String,
    levels: String,
    history: Vec<Value>,
    network: Network,
    private: bool,
    search: bool,
    seen: HashSet<String>,
    active: String,
    failed: Option<String>,
    started: Option<Instant>,
    pending: usize,
    files: Vec<(usize, files::Input)>,
    bytes: i64,
}
enum Action {
    Ignore,
    Answer(Value),
    Run,
    Stop,
}
impl Session {
    fn new(
        declared: &str,
        model: &str,
        level: &str,
        history: Vec<Value>,
        network: Network,
        private: bool,
    ) -> Self {
        Self {
            model: model.into(),
            model_name: String::new(),
            levels: if declared.is_empty() {
                effort::inferred("openai", model)
            } else {
                declared
            }
            .into(),
            effort: effort::resolve("openai", model, declared, level, false).into(),
            history,
            network,
            private,
            search: false,
            seen: HashSet::new(),
            active: String::new(),
            failed: None,
            started: None,
            pending: 0,
            files: Vec::new(),
            bytes: 0,
        }
    }
    fn ready(&self, kind: &str, brand: &str, vm: bool) -> Value {
        if !self.private {
            return json!({"type":"ready","readOnly":true,"modelName":self.model_name,"providerBrand":brand});
        }
        let levels: Vec<_> = self.levels.split_whitespace().collect();
        json!({"type":"ready","model":self.model,"modelName":self.model_name,"providerKind":kind,"providerBrand":brand,"effort":self.effort,
            "levels":levels,"search":"off","vm":vm,"uploads":true})
    }
    fn accept(&mut self, frame: Value) -> Result<Action> {
        let kind = text(&frame, "type");
        let id = text(&frame, "id");
        let body = text(&frame, "text");
        let busy = !self.active.is_empty();
        match kind {
            "cancel" if self.private => return Ok(Action::Stop),
            "search" if self.private => {
                if !busy && let Some(enabled) = frame["enabled"].as_bool() {
                    self.search = enabled;
                }
                return Ok(Action::Answer(
                    json!({"type":"search","enabled":self.search}),
                ));
            }
            "thinking" if self.private => {
                let level = effort::select(
                    "openai",
                    &self.model,
                    &self.levels,
                    body,
                    Some("default"),
                    false,
                );
                if let Ok(value) = level {
                    self.effort = value.into();
                }
                return Ok(Action::Answer(
                    json!({"type":"thinking","accepted":level.is_ok(),"effort":self.effort}),
                ));
            }
            "retry" => {
                if busy || self.failed.as_deref() != Some(id) {
                    return Ok(Action::Ignore);
                }
                self.active = self.failed.take().unwrap();
                self.started = Some(Instant::now());
                return Ok(Action::Run);
            }
            "question" => {}
            "steer" if self.private => {}
            _ => return Err(Error::Session),
        }
        let file = &frame["file"];
        let name = text(file, "name");
        let upload = if self.private && !file.is_null() && attachments::filename(name).is_some() {
            file["data"]
                .as_str()
                .and_then(|s| Base64::decode_vec(s).ok())
        } else {
            None
        };
        let size = upload.as_ref().map_or(-1, |b| b.len() as i64);
        let valid = config::valid_id(id)
            && (file.is_null() || upload.is_some())
            && self.seen.len() < 4096
            && if self.private {
                let (pending, bytes) = if self.failed.is_some() {
                    (0, 0)
                } else {
                    (self.pending, self.bytes)
                };
                receipt::admit_private(id, body, name, size, pending, bytes)
            } else {
                !busy && !body.trim().is_empty() && body.len() <= 16_000
            };
        if !valid || !self.seen.insert(id.into()) {
            return Ok(Action::Answer(if self.private {
                json!({"type":"rejected","id":id,"more":busy})
            } else {
                json!({"type":"error","id":id,"error":"Ungültige Nebenfrage."})
            }));
        }
        if self.failed.is_some() {
            // Only a valid new question replaces the failed one on this socket.
            self.finish(None);
        }
        if let Some(bytes) = upload {
            self.bytes += size;
            self.files
                .push((self.history.len(), files::Input::new(name.into(), bytes)));
        }
        self.history.push(json!({"role":"user","content":body}));
        self.active = id.into();
        self.started.get_or_insert_with(Instant::now);
        self.pending += 1;
        Ok(Action::Run)
    }

    fn active_instructions(&self) -> impl Iterator<Item = &str> {
        self.history
            .iter()
            .rev()
            .take(self.pending)
            .map(|item| text(item, "content"))
    }

    fn completion(
        &self,
        db: &Connection,
        endpoint: Arc<endpoint::Endpoint>,
        machine: Option<&workspace::PrivateWorkspace>,
    ) -> Result<Completion> {
        if !self.files.is_empty()
            && !machine
                .map(|vm| vm.has_target(db))
                .transpose()?
                .unwrap_or(false)
        {
            return Err(Error::ActionRequired(files::VM_REQUIRED));
        }
        let humanizer = if self.private {
            tools::permitted_private(
                db,
                &endpoint,
                &self.model,
                self.active_instructions().map(str::to_owned),
            )?
        } else {
            None
        };
        let mut history = self.history.clone();
        let mut inputs = files::Inputs::default();
        for (index, file) in &self.files {
            let item = &mut history[*index];
            let mut parts = files::text_parts(item);
            inputs.append(&mut parts, file.clone());
            item["content"] = parts.into();
        }
        let mut request = Completion::new(
            endpoint,
            &self.model,
            &self.effort,
            history,
            self.network,
            self.private,
        );
        if self.private {
            request.inputs = inputs;
            request.enable_tools(humanizer);
            if self.search {
                request.enable_web(db)?;
            }
        }
        Ok(request)
    }
    // Keep the pending instruction and its files only in this open socket
    // until explicit retry, replacement, cancellation or disconnect.
    fn fail(&mut self, reason: &str) -> Value {
        self.failed = Some(std::mem::take(&mut self.active));
        self.started = None;
        json!({"type":"error","id":self.failed,"error":reason,"retryable":true})
    }

    fn finish(&mut self, reply: Option<&str>) -> Value {
        if reply.is_some_and(|s| s.len() > if self.private { 1_000_000 } else { 48_000 }) {
            return self.fail("Keine vollständige Antwort.");
        }
        self.failed = None;
        self.files.clear();
        self.bytes = 0;
        let id = std::mem::take(&mut self.active);
        let duration = self
            .started
            .take()
            .map(|start| start.elapsed().as_millis() as u64);
        if let Some(answer) = reply {
            self.history
                .push(json!({"role":"assistant","content":answer}));
            // Keep the side-chat boundary and a bounded tail of prior dialogue.
            let keep = usize::from(!self.private);
            let mut size = 0;
            let mut start = self.history.len();
            for entry in self.history[keep..].iter().rev().take(100) {
                size += text(entry, "content").len();
                if size > 512 * 1024 {
                    break;
                }
                start -= 1;
            }
            self.history.drain(keep..start);
        } else {
            self.history.truncate(self.history.len() - self.pending);
        }
        self.pending = 0;
        match (self.private, reply) {
            (true, Some(text)) => json!({"type":"done","text":text,"durationMillis":duration}),
            (false, Some(text)) => {
                json!({"type":"done","id":id,"text":text,"durationMillis":duration})
            }
            (true, None) => json!({"type":"error"}),
            (false, None) => json!({"type":"error","id":id,"error":"Keine vollständige Antwort."}),
        }
    }

    async fn listen(
        &mut self,
        app: &App,
        access: &Arc<Access>,
        socket: &mut WebSocket,
        machine: Option<Arc<workspace::PrivateWorkspace>>,
    ) -> Result<(u16, &'static str)> {
        let mut changes = app.changed.subscribe();
        let mut check = tokio::time::interval(Duration::from_secs(15));
        let mut activity = Instant::now();
        type InFlight = Pin<Box<dyn Future<Output = Result<Option<String>>> + Send>>;
        let mut active: Option<InFlight> = None;
        let mut shell: Option<vm_terminal::Private> = None;
        let mut frames = mpsc::unbounded_channel::<Value>().1;
        send(
            socket,
            self.ready(
                access.endpoint.kind(),
                access.endpoint.brand(),
                machine.is_some(),
            )
            .to_string(),
        )
        .await?;
        loop {
            tokio::select! {
                _=changes.changed()=>{
                    access.validate(app,self.network,&self.model).await?;
                    if let Some(machine) = &machine {
                        machine.check(app)?;
                    }
                },
                _=check.tick()=>{
                    if activity.elapsed()>=Duration::from_secs(1800){break}
                    access.validate(app,self.network,&self.model).await?;
                    if let Some(machine) = &machine {
                        machine.check(app)?;
                    }
                    if self.network==Network::Vpn && !vpn::available(self.private).await{
                        return Ok((4403, "vpn"));
                    }
                    socket.send(Message::Ping(Bytes::new())).await.map_err(|_|Error::Session)?;
                }
                event=socket.recv()=>{
                    let raw=match event{
                        Some(Ok(Message::Text(raw)))=>raw,
                        Some(Ok(Message::Pong(_)|Message::Ping(_)))=>continue,
                        _=>break
                    };
                    if activity.elapsed()>=Duration::from_secs(1800){break}
                    activity=Instant::now();
                    let frame:Value=serde_json::from_str(&raw).map_err(|_|Error::Session)?;
                    if self.private&&text(&frame,"type")=="activity"{continue}
                    if self.private && frame["type"] == "terminal" {
                        let id = text(&frame, "id");
                        if !config::valid_id(id) {
                            continue;
                        }
                        let command = &frame["frame"];
                        if command["type"] == "open" {
                            access.validate(app,self.network,&self.model).await?;
                            let result = if shell.is_some() || active.is_some() {
                                Err("Diese Unterhaltung hat bereits eine laufende MicroVM.".into())
                            } else if let Some(machine) = &machine {
                                vm_terminal::Private::open(
                                    id, command, app.clone(), self.network, machine.clone(),
                                )
                            } else {
                                Err("Keine MicroVM für diesen privaten Chat verfügbar.".into())
                            };
                            match result {
                                Ok(terminal) => shell=Some(terminal),
                                Err(error) => terminal_frame(socket,id,json!({"type":"error","message":error.message()})).await?,
                            }
                        } else if let Some(terminal) = &shell && terminal.id == id {
                            if command["type"] == "close" {
                                shell = None;
                            } else if let Err(error) = terminal.input(command.clone()) {
                                shell = None;
                                terminal_frame(socket,id,json!({"type":"error","message":error.message()})).await?;
                            }
                        }
                        continue;
                    }
                    if self.private && shell.is_some()
                        && matches!(text(&frame,"type"),"question"|"steer"|"retry")
                    {
                        send(socket,json!({"type":"rejected","id":frame["id"],"more":false}).to_string()).await?;
                        continue;
                    }
                    access.validate(app,self.network,&self.model).await?;
                    if self.network==Network::Vpn && !vpn::available(self.private).await{
                        return Ok((4403, "vpn"));
                    }
                    if let Some(machine) = &machine && frame["type"] == "placement" {
                        let error = if active.is_some() || shell.is_some() {
                            Some("Warte, bis die laufende Arbeit beendet ist.")
                        } else {
                            machine.select(app, text(&frame, "target")).err().map(|error| error.message())
                        };
                        send(socket,json!({"type":"placement","error":error}).to_string()).await?;
                        continue;
                    }
                    if let Some(machine) = &machine && text(&frame,"type")=="ssh" {
                        let compatible=frame["compatible"]==true;
                        let workspace=machine.clone();
                        let answer=blocking(move ||{
                            Ok(workspace.keys(compatible).unwrap_or_else(|_|json!({"type":"ssh","key":"","accepted":false})))
                        }).await?;
                        send(socket,answer.to_string()).await?;
                        continue
                    }
                    let prior=self.active.clone();
                    match self.accept(frame)?{
                        Action::Ignore=>continue,
                        Action::Answer(reply)=>{
                            send(socket,reply.to_string()).await?;
                        }
                        Action::Stop=>{
                            active=None;
                            self.finish(None);
                            send(socket,json!({"type":"done"}).to_string()).await?;
                        }
                        Action::Run=>{
                            drop(active.take());
                            if !prior.is_empty(){
                                send(socket,json!({"type":"discard","id":prior}).to_string()).await?;
                            }
                            if self.private{
                                send(socket,json!({"type":"accepted","id":self.active}).to_string()).await?;
                            }
                            let (tx,rx)=mpsc::unbounded_channel();
                            frames=rx;
                            let selected = app.store().and_then(|store| {
                                self.completion(&store.db, access.endpoint.clone(), machine.as_deref())
                            });
                            let mut request = match selected {
                                Ok(request) => request,
                                Err(error) => {
                                    send(socket, self.fail(error.message()).to_string()).await?;
                                    continue;
                                }
                            };
                            if let Some(machine) = &machine {
                                request.private_vm(machine.clone());
                            }
                            if !self.private {request.owner=Some(access.account.clone());}
                            let (app,id,private)=(app.clone(),self.active.clone(),self.private);
                            active=Some(Box::pin(async move{
                                let mut sent=0;
                                let notify = |update: Update<'_>| {

                                    let frame=match update{
                                        Update::Preview(text)=>{
                                            if !private&&text.len()>48_000{return Ok(())}
                                            let fragment=text.get(sent..).ok_or(Error::Internal)?;
                                            sent=text.len();
                                            json!({"type":if private{"preview"}else{"delta"},"id":id,"text":fragment})
                                        }
                                        Update::Thinking(text)=>json!({"type":"reasoning_preview","id":id,"text":text}),
                                        Update::VmStarting=>json!({"type":"vm_starting"}),
                                        Update::Next=>{
                                            sent=0;
                                            if private{json!({"type":"discard","id":id})}else{json!({"type":"reset","id":id,"text":""})}
                                        }
                                        Update::Retry(info)=>{
                                            sent=0;
                                            if private{json!({"type":"retry","retry":info})}else{json!({"type":"reset","id":id,"text":"","retry":info})}
                                        }
                                        Update::Resuming if private=>json!({"type":"resuming"}),
                                        Update::Resuming=>json!({"type":"reset","id":id,"text":""})
                                    };
                                    tx.send(frame).map_err(|_|Error::Session)
                                };
                                let record = |entry| std::future::ready(match entry {
                                    turns::Record::Tool(activity, _) => activity.private_frames().and_then(|frames|{
                                        for frame in frames{tx.send(frame).map_err(|_|Error::Session)?;}
                                        Ok(true)
                                    }),
                                    // Neither private chats nor side questions write a ledger.
                                    _ => Ok(true),
                                });
                                if private {
                                    turns::infer(&app, request, &std::sync::atomic::AtomicBool::new(false), notify, record).await
                                } else {
                                    turns::answer(&app, request, notify, record).await
                                }
                            }));
                        }
                    }
                }
                result=async{shell.as_mut().unwrap().next().await},if shell.is_some()=>{
                    if let Some(frame) = result {
                        let done = matches!(text(&frame,"type"),"exit"|"error");
                        terminal_frame(socket,&shell.as_ref().unwrap().id,frame).await?;
                        if done { shell=None; }
                    } else {
                        shell=None;
                    }
                }
                Some(frame)=frames.recv(),if active.is_some()=>{
                    send(socket,frame.to_string()).await?;
                }
                result=async{active.as_mut().unwrap().await},if active.is_some()=>{
                    active=None;
                    access.validate(app,self.network,&self.model).await?;
                    while let Ok(frame)=frames.try_recv(){send(socket,frame.to_string()).await?;}
                    let end=match result {
                        Ok(Some(reply)) => self.finish(Some(&reply)),
                        Ok(None) => self.fail("Keine vollständige Antwort."),
                        Err(Error::Session) => return Err(Error::Session),
                        Err(error) => self.fail(error.message()),
                    };
                    send(socket,end.to_string()).await?;
                }
            }
        }
        Ok((1000, ""))
    }
}

async fn terminal_frame(socket: &mut WebSocket, id: &str, frame: Value) -> Result<()> {
    send(
        socket,
        json!({"type":"terminal","id":id,"frame":frame}).to_string(),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_reuses_pending_turn_only_on_the_original_socket() {
        for private in [false, true] {
            let mut session = Session::new("", "fixture", "", vec![], Network::Vpn, private);
            let mut frame = json!({"type":"question","id":"a","text":"read"});
            if private {
                frame["file"] = json!({"name":"test.txt","data":"YWJj"});
            }
            assert!(matches!(session.accept(frame), Ok(Action::Run)));
            let failed = session.fail("offline");
            assert_eq!(failed["id"], "a");
            let retry = json!({"type":"retry","id":"a"});
            assert!(matches!(session.accept(retry.clone()), Ok(Action::Run)));
            assert!(matches!(session.accept(retry.clone()), Ok(Action::Ignore)));
            assert_eq!(session.pending, 1);
            assert_eq!(session.history.len(), 1);
            if private {
                assert_eq!(session.files[0].1.bytes(), b"abc");
            }
            session.fail("offline");
            let next = json!({"type":"question","id":"b","text":"new"});
            assert!(matches!(session.accept(next), Ok(Action::Run)));
            assert!(session.files.is_empty());
            assert_eq!(session.history.len(), 1);
            session.finish(Some("ok"));
            assert!(matches!(session.accept(retry), Ok(Action::Ignore)));
        }
    }

    #[test]
    fn private_effort_respects_discovered_levels() {
        let mut chat = Session::new("low high", "custom", "high", vec![], Network::Vpn, true);
        assert_eq!(
            chat.ready("openai", "openai", false)["levels"],
            json!(["low", "high"])
        );
        let Ok(Action::Answer(answer)) = chat.accept(json!({"type":"thinking","text":"medium"}))
        else {
            panic!()
        };
        assert_eq!(answer["accepted"], false);
        assert_eq!(chat.effort, "high");
    }

    #[test]
    fn attachments_live_only_until_the_active_inputs_finish() {
        let mut private = Session::new("", "fixture", "", vec![], Network::Vpn, true);
        let mut side = Session::new("", "fixture", "", vec![], Network::Direct, false);
        let mut frame = json!({"type":"question","id":"a","text":"read","file":{"name":"test.txt","data":"YWJj"}});
        assert!(matches!(side.accept(frame.clone()), Ok(Action::Answer(_))));
        frame["text"] = "".into();
        assert!(matches!(private.accept(frame.clone()), Ok(Action::Run)));
        assert_eq!(private.bytes, 3);
        assert_eq!(private.files[0].1.bytes(), b"abc");
        assert!(!private.history[0].to_string().contains("abc"));
        frame["id"] = "b".into();
        frame["file"]["data"] = "invalid base64".into();
        assert!(matches!(private.accept(frame), Ok(Action::Answer(_))));
        private.finish(Some("ok"));
        assert!(private.files.is_empty() && private.bytes == 0);
    }
    #[test]
    fn private_attachment_waits_for_a_vm_and_retries_with_only_a_reference() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE settings(name,value)")
            .unwrap();
        let endpoint = Arc::new(endpoint::Endpoint::default());
        let mut chat = Session::new("", "fixture", "", vec![], Network::Vpn, true);
        let frame = json!({"type":"question","id":"a","text":"",
            "file":{"name":"test.txt","data":"c2VjcmV0"}});
        assert!(matches!(chat.accept(frame), Ok(Action::Run)));
        assert!(matches!(
            chat.completion(&db, endpoint.clone(), None),
            Err(Error::ActionRequired(files::VM_REQUIRED))
        ));
        chat.fail(files::VM_REQUIRED);
        assert!(matches!(
            chat.accept(json!({"type":"retry","id":"a"})),
            Ok(Action::Run)
        ));
        let vm = workspace::PrivateWorkspace::new("user", "machine:test");
        let req = chat.completion(&db, endpoint, Some(&vm)).unwrap();
        let (entry, file) = req.inputs.iter().next().unwrap();
        assert_eq!(entry.name, "test.txt");
        assert_eq!(file.bytes(), b"secret");
        assert_eq!(chat.history[0]["content"], "");
    }

    #[test]
    fn private_steering_stays_in_one_socket() {
        let mut chat = Session::new("", "gpt-5.3", "", vec![], Network::Vpn, true);
        assert!(chat.ready("openai", "openai", false)["vm"] == false);
        for (kind, id) in [("question", "one"), ("steer", "two")] {
            let frame = json!({"type":kind,"id":id,"text":id});
            assert!(matches!(chat.accept(frame.clone()), Ok(Action::Run)));
            assert!(
                matches!(chat.accept(frame),Ok(Action::Answer(data)) if data["type"]=="rejected")
            );
        }
        assert_eq!(chat.history.len(), 2);
        assert_eq!(
            chat.active_instructions().collect::<Vec<_>>(),
            ["two", "one"]
        );
        let done = chat.finish(Some("done"));
        assert_eq!(done["text"], "done");
        assert!(done["durationMillis"].is_u64());
        assert!(chat.started.is_none());
        assert_eq!(chat.active_instructions().count(), 0);
        assert_eq!(chat.history.len(), 3);
        assert!(
            matches!(chat.accept(json!({"type":"thinking","text":"low"})),Ok(Action::Answer(data)) if data["accepted"]==true)
        );
        chat.accept(json!({"type":"question","id":"lost","text":"interrupted"}))
            .unwrap();
        chat.finish(None);
        assert_eq!(chat.history.len(), 3);
        let fresh = Session::new("", "gpt-5.3", "", vec![], Network::Vpn, true);
        assert!(fresh.history.is_empty() && fresh.seen.is_empty());
    }

    #[test]
    fn private_search_is_opt_in_for_each_socket() {
        let frame = json!({"type":"search","enabled":true});
        let mut private = Session::new("", "fixture", "", vec![], Network::Tor, true);
        assert!(!private.search);
        assert!(matches!(private.accept(frame.clone()),
            Ok(Action::Answer(reply)) if reply["enabled"] == true));
        let fresh = Session::new("", "fixture", "", vec![], Network::Tor, true);
        assert!(!fresh.search);
        let mut side = Session::new("", "fixture", "", vec![], Network::Tor, false);
        assert!(side.accept(frame).is_err());
    }

    #[test]
    fn private_chat_rejects_repository_management() {
        let mut private = Session::new("", "fixture", "", vec![], Network::Tor, true);
        for kind in ["repository", "gitRepositories", "attachGitRepository"] {
            assert!(private.accept(json!({"type":kind})).is_err());
        }
    }
}
