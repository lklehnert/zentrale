//! The queue is durable. One task per active chat drives delivery, streaming,
//! steering and retry. A generation change cancels an outstanding request.
use super::*;

use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use zentrale_engine::{inference::Protocol, receipt::RETRY_SECONDS, stream::Stream};

pub struct Runner {
    slots: Mutex<HashMap<String, watch::Sender<u64>>>,
    endpoint: String,
    pub private_model: String,
    pub vpn: Option<vpn::Route>,
    fingerprint: String,
    model: String,
    key: Zeroizing<String>,
}
impl Runner {
    pub fn new() -> database::Result<Self> {
        let endpoint = env::var("ZENTRALE_CHAT_URL").unwrap_or_default();
        let model = env::var("ZENTRALE_MODEL").unwrap_or_default();
        let key = Zeroizing::new(match env::var_os("ZENTRALE_API_KEY_FILE") {
            Some(path) => std::fs::read_to_string(path)?.trim().to_owned(),
            None => String::new(),
        });
        if !endpoint.is_empty() {
            let uri = endpoint.parse::<Uri>()?;
            if uri.authority().is_none()
                || uri.authority().unwrap().as_str().contains('@')
                || uri.query().is_some()
                || !(uri.scheme_str() == Some("https")
                    || uri.scheme_str() == Some("http")
                        && matches!(uri.host(), Some("localhost" | "127.0.0.1" | "[::1]")))
            {
                return Err("invalid model endpoint, use HTTPS or a loopback address".into());
            }
            if model.is_empty()
                || model.len() > 256
                || model.chars().any(char::is_control)
                || key.chars().any(char::is_control)
            {
                return Err("invalid ZENTRALE_MODEL or key".into());
            }
        } else if !model.is_empty() || !key.is_empty() {
            return Err("missing ZENTRALE_CHAT_URL".into());
        }
        let private_model = env::var("ZENTRALE_PRIVATE_MODEL").unwrap_or_default();
        let vpn = env::var("ZENTRALE_VPN_IP")
            .ok()
            .map(|ip| vpn::Route::new(&endpoint, &ip))
            .transpose()?;
        if private_model.len() > 256
            || private_model.chars().any(char::is_control)
            || (!private_model.is_empty() && vpn.is_none())
        {
            return Err("private chats require a valid model and a VPN route".into());
        }
        let fingerprint = accounts::digest(&endpoint);
        Ok(Self {
            slots: Mutex::new(HashMap::new()),
            endpoint,
            private_model,
            vpn,
            fingerprint,
            model,
            key,
        })
    }
    pub fn destination(&self) -> &str {
        &self.fingerprint
    }
    pub fn model(&self) -> &str {
        &self.model
    }
    pub fn allowed(&self, db: &Connection, user: &Value, agent: &Value) -> Result<()> {
        if agent["requireVpn"] == true && self.vpn.is_none() {
            return Err("Kein bestätigter VPN-Tunnel verfügbar.".into());
        }
        self.account_allowed(user)?;
        if agent["providerId"] != "native"
            || agent["nativeEndpoint"] != self.fingerprint
            || agent["chatOwnerId"] != user["id"]
        {
            return Err("Das ursprüngliche Modell ist nicht verbunden.".into());
        }
        models::available(db, agent)
    }
    pub fn account_allowed(&self, user: &Value) -> Result<()> {
        if user["disabled"] == true
            || user["monthlyTokenLimit"].as_i64().unwrap_or_default() != 0
            || user["monthlyCostLimit"].as_f64().unwrap_or_default() != 0.0
        {
            return Err("Für dieses Konto ist keine Abrechnung verfügbar.".into());
        }
        if self.endpoint.is_empty() {
            return Err("Kein Modellserver konfiguriert.".into());
        }
        Ok(())
    }
}

pub fn recover(app: App) -> database::Result<()> {
    let chats=app.store.lock().map_err(|_|"store unavailable")?.db.prepare(
        "SELECT DISTINCT q.parent_id FROM work_queue q JOIN active_conversations a ON a.id=q.parent_id
         WHERE q.kind='agent_input' AND q.recoverable AND a.parent_id='' AND a.data->>'nativeEndpoint'=?")?
        .query_map([app.turns.destination()],|row|row.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for agent in chats {
        wake(app.clone(), agent, false)
    }
    Ok(())
}

pub fn wake(app: App, agent: String, interrupt: bool) {
    let mut slots = app.turns.slots.lock().unwrap();
    if let Some(active) = slots.get(&agent) {
        active.send_modify(|g| {
            if interrupt {
                *g += 1
            }
        });
        return;
    }
    let (wake, mut signals) = watch::channel(0u64);
    slots.insert(agent.clone(), wake);
    drop(slots);
    tokio::spawn(async move {
        loop {
            let generation = *signals.borrow_and_update();
            let result = run(&app, &agent, generation, &mut signals).await;
            if let Err(cause) = &result {
                let (app, agent, reason) = (app.clone(), agent.clone(), cause.message());
                if blocking(move || block(&app, &agent, reason)).await.is_err() {
                    eprintln!("unable to record a blocked instruction")
                }
            }
            let mut slots = app.turns.slots.lock().unwrap();
            if result.is_ok_and(|more| more) || signals.has_changed().unwrap_or(false) {
                continue;
            }
            slots.remove(&agent);
            break;
        }
    });
}
pub fn control(db: &Connection, agent: &str, action: &str, id: &str) -> Result<()> {
    if action == "cancelInput" {
        if db.execute("UPDATE work_queue SET data=json_set(data,'$.status','cancelled') WHERE kind='agent_input' AND parent_id=? AND id=? AND state IN ('queued','pending','paused','blocked') AND data->>'deliveredAt'=?",[agent,id,chat::ZERO])?!=1{
            return Err("Nachricht bereits zugestellt.".into())
        }
        return Ok(());
    }
    let tx = db.unchecked_transaction()?;
    if action == "stopAgent" {
        tx.execute("UPDATE work_queue SET data=json_set(data,'$.status','paused') WHERE kind='agent_input' AND parent_id=? AND state IN ('active','pending','queued')",[agent])?;
        status(&tx, agent, "stopped", "")?;
    } else {
        tx.execute("UPDATE work_queue SET data=json_set(data,'$.status',CASE WHEN data->>'deliveredAt'<>? THEN 'active' WHEN data->>'mode'='queue' THEN 'queued' ELSE 'pending' END) WHERE kind='agent_input' AND parent_id=? AND state IN ('paused','blocked')",[chat::ZERO,agent])?;
        status(&tx, agent, "idle", "")?;
    }
    tx.commit()?;
    Ok(())
}
fn status(db: &Connection, agent: &str, state: &str, error: &str) -> Result<()> {
    db.execute("UPDATE conversations SET data=json_set(data,'$.status',?,'$.error',?) WHERE kind='agent' AND id=?",[state,error,agent])?;
    Ok(())
}

pub struct Completion {
    body: Value,
    vpn: bool,
    private: bool,
}
impl Completion {
    pub fn new(model: &str, level: &str, history: Vec<Value>, vpn: bool, private: bool) -> Self {
        let mut body = json!({"model":model,"stream":true,"messages":history});
        if !matches!(level, "" | "default") {
            body["reasoning_effort"] = level.into();
        }
        Self { body, vpn, private }
    }
}
fn authorized(app: &Service, db: &Connection, agent: &str) -> Result<Value> {
    let (a, user) = db
        .query_row(
            "SELECT a.data,json_object('id',u.id,'monthlyCostLimit',u.monthly_cost_limit,
           'monthlyTokenLimit',u.monthly_token_limit)
         FROM active_conversations a JOIN users u ON a.owner_id=u.id AND NOT u.disabled
         WHERE a.id=? AND a.parent_id=''",
            [agent],
            |r| Ok((r.get::<_, Value>(0)?, r.get::<_, Value>(1)?)),
        )
        .optional()?
        .ok_or(chat::GONE)?;
    app.turns.allowed(db, &user, &a)?;
    Ok(a)
}

fn block(app: &Service, agent: &str, reason: &str) -> Result<()> {
    let mut store = app.store()?;
    let tx = store.db.transaction()?;
    if tx.execute(
        "UPDATE work_queue SET data=json_set(data,'$.status','blocked')
        WHERE parent_id=? AND kind='agent_input' AND recoverable",
        [agent],
    )? > 0
    {
        status(&tx, agent, "error", reason)?;
        tx.commit()?;
        app.changed.send_replace(());
    }
    Ok(())
}

fn prepare(app: &Service, agent: &str) -> Result<Option<Completion>> {
    let mut guard = app.store()?;
    let tx = guard.db.transaction()?;
    let a = authorized(app, &tx, agent)?;
    let active = |db: &Connection| {
        db.query_row("SELECT EXISTS(SELECT 1 FROM work_queue WHERE parent_id=? AND kind='agent_input' AND state='active')",[agent],|r|r.get::<_,bool>(0))
    };
    let mut inputs = chat::rows(
        &tx,
        "SELECT data FROM work_queue WHERE parent_id=? AND kind='agent_input' AND state='pending' ORDER BY created_at,rowid",
        [agent],
    )?;
    if inputs.is_empty() && !active(&tx)? {
        inputs = chat::rows(
            &tx,
            "SELECT data FROM work_queue WHERE parent_id=? AND kind='agent_input' AND state='queued' ORDER BY created_at,rowid LIMIT 1",
            [agent],
        )?;
        if inputs.is_empty() {
            return Ok(None);
        }
    }
    for input in inputs {
        let key = text(&input, "id");
        let at = timestamp(&tx)?;
        let message = json!({"id":key,"agentId":agent,"role":"user","content":input["text"],"lineageId":input["lineageId"],"attachments":input["attachments"],"createdAt":iso(&at)});
        tx.execute(
            "INSERT INTO transcript(kind,id,parent_id,data,created_at) VALUES('message',?,?,?,?)",
            params![key, agent, message, at],
        )?;
        tx.execute("UPDATE work_queue SET data=json_set(data,'$.status','active','$.deliveredAt',?) WHERE kind='agent_input' AND id=? AND parent_id=?",[&at,key,agent])?;
        if !text(&input, "text").trim().is_empty() {
            let title = text(&input, "text")
                .trim()
                .lines()
                .next()
                .unwrap()
                .chars()
                .take(80)
                .collect::<String>();
            tx.execute("UPDATE conversations SET data=json_set(data,'$.name',?,'$.chatNamed',json('true')) WHERE id=? AND kind='agent' AND named=0",[&title,agent])?;
        }
    }
    let mut history = chat::rows(
        &tx,
        "SELECT json_object('role',role,'content',data->>'content','attachments', CASE WHEN EXISTS(SELECT 1 FROM work_queue i WHERE i.kind='agent_input' AND i.id=transcript.id AND i.parent_id=transcript.parent_id AND i.state='active') THEN data->'attachments' END) FROM transcript WHERE kind='message' AND parent_id=? AND role IN ('user','assistant') ORDER BY created_at DESC,id DESC LIMIT 100",
        [agent],
    )?;
    for message in &mut history {
        message["content"] = files::content(&tx, agent, message)?;
        message.as_object_mut().unwrap().remove("attachments");
    }
    let prompt = tx
        .query_row(
            "SELECT value FROM settings WHERE name='short_chat_system_prompt'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .unwrap_or_default();
    let memory = accounts::memory(&tx, text(&a, "chatOwnerId"))?;
    if memory["enabled"] == true
        && let Some(recalled) = zentrale_engine::memory::recall(&memory["entries"].to_string(), 0)
            .filter(|s| !s.is_empty())
    {
        history.push(json!({"role":"system","content":recalled}));
    }
    if !prompt.is_empty() {
        history.push(json!({"role":"system","content":prompt}))
    }
    history.reverse();
    let body = Completion::new(
        text(&a, "modelId"),
        text(&a, "reasoningLevel"),
        history,
        a["requireVpn"] == true,
        false,
    );
    status(&tx, agent, "running", "")?;
    tx.commit()?;
    app.changed.send_replace(());
    Ok(Some(body))
}

async fn run(
    app: &App,
    agent: &str,
    generation: u64,
    signals: &mut watch::Receiver<u64>,
) -> Result<bool> {
    let mut permissions = app.permissions.subscribe();
    let Some(body) = blocking({
        let (app, agent) = (app.clone(), agent.to_owned());
        move || prepare(&app, &agent)
    })
    .await?
    else {
        return Ok(false);
    };
    if *signals.borrow() != generation {
        return Ok(true);
    }
    let mut response = id()?;
    let result = {
        let request = infer(&app.turns, &body, |update| {
            match update {
                Update::Preview(visible) => publish(app, agent, &response, visible, "running"),
                Update::Retry => publish(app, agent, &response, "", "cancelled"),
                Update::Resuming => response = id()?,
            }
            Ok(())
        });
        tokio::pin!(request);
        loop {
            tokio::select! {
                biased;
                _=signals.changed()=>if *signals.borrow()!=generation{break Ok(None)},
                _=permissions.changed()=>{
                    let(app,agent)=(app.clone(),agent.to_owned());
                    if let Err(cause)=blocking(move ||authorized(&app,&app.store()?.db,&agent)).await {
                        break Err(cause)
                    }
                }
                result=&mut request=>break result.map(Some),
            }
        }
    };
    let Ok(Some(reply)) = result else {
        publish(app, agent, &response, "", "cancelled");
        return result.map(|_| true);
    };
    let (app, agent) = (app.clone(), agent.to_string());
    blocking(move || {
        let complete = finish(&app, &agent, &response, reply);
        publish(
            &app,
            &agent,
            &response,
            "",
            if matches!(complete, Ok(true)) {
                "done"
            } else {
                "cancelled"
            },
        );
        complete
    })
    .await
}

fn finish(app: &Service, agent: &str, response: &str, reply: Option<Value>) -> Result<bool> {
    let mut store = app.store()?;
    let tx = store.db.transaction()?;
    let ready=tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM work_queue WHERE parent_id=?1 AND kind='agent_input' AND state='active')
            AND NOT EXISTS(SELECT 1 FROM work_queue WHERE parent_id=?1 AND kind='agent_input' AND state='pending')",
        [agent],|r|r.get::<_,bool>(0))?;
    if !ready {
        return Ok(false);
    }
    authorized(app, &tx, agent)?;
    let Some(reply) = reply else {
        return Err(
            "Das Modell hat keine vollständige Antwort geliefert. Bitte erneut versuchen.".into(),
        );
    };
    let at = timestamp(&tx)?;
    let message = json!({"id":response,"agentId":agent,"role":"assistant","content":reply["text"],"createdAt":iso(&at)});
    tx.execute(
        "INSERT INTO transcript(kind,id,parent_id,data,created_at) VALUES('message',?,?,?,?)",
        params![response, agent, message, at],
    )?;
    status(&tx, agent, "idle", "")?;
    tx.execute(
        "UPDATE work_queue SET data=json_set(data,'$.status','completed')
        WHERE parent_id=? AND kind='agent_input' AND state='active'",
        [agent],
    )?;
    tx.commit()?;
    app.changed.send_replace(());
    Ok(true)
}
fn publish(app: &Service, agent: &str, id: &str, body: &str, state: &str) {
    let frame = json!({"id":id,"agentId":agent,"text":body,"revision":body.len(),"snapshot":true,"status":state});
    let _ = app.live.send((
        agent.to_owned(),
        json!({"type":"response","data":frame.to_string()}).to_string(),
    ));
}

pub enum Update<'a> {
    Preview(&'a str),
    Retry,
    Resuming,
}

/// Every conversation uses the same retry schedule. The caller owns the
/// future so steering, cancellation and logout also drop the child process.
pub async fn infer(
    runner: &Runner,
    request: &Completion,
    mut notify: impl FnMut(Update<'_>) -> Result<()>,
) -> Result<Option<Value>> {
    for attempt in 0..=RETRY_SECONDS.len() {
        if request.vpn && !vpn::available(request.private).await {
            return Ok(None);
        }
        if attempt > 0 {
            notify(Update::Resuming)?
        }
        if let Ok(reply) = stream(runner, request, |body| notify(Update::Preview(body))).await {
            return Ok(Some(reply));
        }
        notify(Update::Retry)?;
        let Some(delay) = RETRY_SECONDS.get(attempt) else {
            break;
        };
        tokio::time::sleep(Duration::from_secs(*delay as u64)).await;
    }
    Ok(None)
}

// Credentials and prompt travel over stdin. Output, inherited proxies,
// configuration files and redirects cannot override the configured route.
async fn stream(
    runner: &Runner,
    request: &Completion,
    mut preview: impl FnMut(&str) -> Result<()>,
) -> std::io::Result<Value> {
    use std::io::Error;
    let bad = || Error::other("incomplete model response");
    let body = &request.body;
    let mut config = Zeroizing::new(String::new());
    if !runner.key.is_empty() {
        config.push_str(&format!(
            "header = {}\n",
            json!(format!("Authorization: Bearer {}", runner.key.as_str()))
        ));
    }
    config.push_str(&format!("data-binary = {}\n", json!(body.to_string())));
    let mut cmd = tokio::process::Command::new("curl");
    cmd.arg("-q");
    if request.vpn {
        runner.vpn.as_ref().ok_or_else(bad)?.bind(&mut cmd);
    }
    let mut child = cmd
        .env_clear()
        .args([
            "--silent",
            "--no-buffer",
            "--fail",
            "--globoff",
            "--proto",
            "=https,http",
            "--connect-timeout",
            "15",
            "--max-time",
            "300",
            "--header",
            "Content-Type: application/json",
            "--config",
            "-",
            "--url",
            &runner.endpoint,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(config.as_bytes())
        .await?;
    drop(config);
    let mut lines = BufReader::new(child.stdout.take().unwrap().take(16 * 1024 * 1024 + 1)).lines();
    let mut bytes = 0;
    let mut stream = Stream::default();
    let mut last = 0;
    let mut tick = tokio::time::Instant::now();
    loop {
        let line = lines.next_line().await?;
        bytes += line.as_ref().map_or(0, |s| s.len() + 1);
        if bytes > 16 * 1024 * 1024 {
            return Err(bad());
        }
        let event = stream.line(Protocol::Chat, line.as_deref());
        let visible = stream.visible_text();
        if visible.len() > 1_000_000 {
            return Err(bad());
        }
        if visible.len() > last && (last == 0 || tick.elapsed() >= Duration::from_millis(60)) {
            preview(visible).map_err(|_| bad())?;
            last = visible.len();
            tick = tokio::time::Instant::now();
        }
        if let Some(event) = event {
            let reply = Protocol::Chat.reply(&event["result"]).map_err(|_| bad())?;
            if reply["unexpectedToolCall"] == true
                || reply["truncated"] == true
                || text(&reply, "text").is_empty()
            {
                return Err(bad());
            }
            if line.is_none() && !child.wait().await?.success() {
                return Err(bad());
            }
            return Ok(reply);
        }
        if line.is_none() {
            return Err(bad());
        }
    }
}
