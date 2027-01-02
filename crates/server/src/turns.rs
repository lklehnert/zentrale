//! The queue is durable. One task per active chat drives delivery, streaming,
//! steering and retry. A generation change cancels an outstanding request.
use super::*;

use std::collections::{HashSet, VecDeque};
use zentrale_engine::{
    inference::Protocol,
    receipt::ModelRetry,
    stream::{self, Function, FunctionError},
};

mod context;
mod inference;
mod recovery;
mod rewrite;
mod verified;

pub struct Runner {
    budget: budget::Budget,
    slots: Mutex<HashMap<String, watch::Sender<u64>>>,
    pub config: endpoint::ConnectionConfig,
    pub routes: routes::Routes,
}
impl Runner {
    pub fn new(store: &mut Store) -> database::Result<Self> {
        let config = endpoint::ConnectionConfig::load(store)?;
        let endpoint = config.current();
        let private_model = env::var("ZENTRALE_PRIVATE_MODEL").unwrap_or_default();
        let vpn = vpn::Route::configured(&endpoint.url)?;
        if vpn
            .as_ref()
            .is_some_and(|route| route.nameserver().is_none())
            && endpoint.verified(&endpoint.model).is_some()
        {
            return Err(
                "The verified inference SDK cannot bind to the configured VPN route".into(),
            );
        }
        if private_model.len() > 256
            || private_model.chars().any(char::is_control)
            || (!private_model.is_empty() && vpn.is_none() && !tor::Tor::supports(&endpoint))
        {
            return Err("private chats require a valid model and a protected route".into());
        }
        let budget = budget::Budget::configured()?;
        let tx = store.db.transaction()?;
        config.install(&tx, &private_model)?;
        tx.commit()?;
        let vpn = vpn::Controller::load(store, vpn)?;
        Ok(Self {
            budget,
            slots: Mutex::new(HashMap::new()),
            config,
            routes: routes::Routes::new(vpn),
        })
    }
    pub fn destination(&self) -> String {
        self.config.current().destination()
    }
    pub fn allowed(&self, db: &Connection, user: &Value, agent: &Value) -> Result<()> {
        self.authorize(db, user, agent)?;
        if Network::read(agent, "requireVpn")? == Network::Vpn
            && !self.routes.vpn.route().is_some_and(|route| {
                route.nameserver().is_some() || agent["providerId"] == endpoint::PRIMARY
            })
        {
            return Err("Kein bestätigter VPN-Tunnel verfügbar.".into());
        }
        Ok(())
    }

    fn authorize(&self, db: &Connection, user: &Value, agent: &Value) -> Result<()> {
        self.account_allowed(user)?;
        let network = Network::read(agent, "requireVpn")?;
        if agent["chatOwnerId"] != user["id"] {
            return Err(Error::Session);
        }
        let owner = Some(text(user, "id"));
        let endpoint = self.config.resolve(
            text(agent, "providerId"),
            text(agent, "nativeEndpoint"),
            owner,
        )?;
        if network == Network::Tor && !tor::Tor::supports(&endpoint) {
            return Err("Tor erfordert einen kompatiblen HTTPS-Modellserver.".into());
        }
        models::available(db, agent, owner)
    }
    pub fn account_allowed(&self, user: &Value) -> Result<()> {
        if user["disabled"] == true {
            return Err(Error::Session);
        }
        if !self.config.connected(text(user, "id")) {
            return Err("Kein Modellserver konfiguriert.".into());
        }
        Ok(())
    }
}

pub fn recover(app: App) -> database::Result<()> {
    let chats=app.store.lock().map_err(|_|"store unavailable")?.db.prepare(
        "SELECT DISTINCT q.parent_id FROM work_queue q JOIN active_conversations a ON a.id=q.parent_id
         JOIN model_catalog p ON p.kind='provider' AND p.id=a.data->>'providerId'
         WHERE q.kind='agent_input' AND q.recoverable AND a.parent_id=''
           AND a.data->>'nativeEndpoint'=p.data->>'nativeEndpoint' AND p.data->>'inactive' IS NOT 1
           AND coalesce(p.owner_id,'') IN ('',a.owner_id)")?
        .query_map([],|row|row.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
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
            if matches!(result, Err(Error::StorageBusy)) {
                // This turn retains its input and any committed checkpoint.
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(1)) => {},
                    _ = signals.changed() => {},
                }
                continue;
            }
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
/// Return whether the worker needs a wake-up. A repeated retry must not
/// interrupt an already resumed generation or enqueue a second instruction.
pub fn control(db: &Connection, agent: &str, action: &str, id: &str) -> Result<bool> {
    if action == "cancelInput" {
        if db.execute("UPDATE work_queue SET data=json_set(data,'$.status','cancelled') WHERE kind='agent_input' AND parent_id=? AND id=? AND state IN ('queued','pending','paused','blocked') AND data->>'deliveredAt'=?",[agent,id,chat::ZERO])?!=1{
            return Err("Nachricht bereits zugestellt.".into())
        }
        return Ok(false);
    }
    let tx = db.unchecked_transaction()?;
    if action == "stopAgent" {
        pause(&tx, agent)?;
    } else {
        let resumed = tx.execute(
            "UPDATE work_queue SET data=json_set(data,'$.status',CASE
                 WHEN data->>'deliveredAt'<>?1 THEN 'active'
                 WHEN data->>'mode'='queue' THEN 'queued' ELSE 'pending' END,
                 '$.resumedAt',CASE WHEN data->>'deliveredAt'<>?1 THEN ?4 END)
             WHERE kind='agent_input' AND parent_id=?2 AND state IN ('paused','blocked')
               AND (?3='' OR EXISTS(SELECT 1 FROM work_queue
                   WHERE kind='agent_input' AND parent_id=?2 AND id=?3 AND state IN ('paused','blocked')))",
            [chat::ZERO, agent, id, &iso(&timestamp(&tx)?)],
        )?;
        if resumed == 0 && !id.is_empty() {
            return Ok(false);
        }
        status(&tx, agent, "idle", "")?;
    }
    tx.commit()?;
    Ok(true)
}

pub fn pause(db: &Connection, agent: &str) -> Result<()> {
    db.execute(
        "UPDATE work_queue SET data=json_set(data,'$.status','paused')
         WHERE kind='agent_input' AND parent_id=? AND state IN ('active','pending','queued')",
        [agent],
    )?;
    status(db, agent, "stopped", "")
}

fn status(db: &Connection, agent: &str, state: &str, error: &str) -> Result<()> {
    db.execute(
        "UPDATE conversations SET data=json_set(json_remove(data,'$.runRetry'),'$.status',?,'$.error',?,'$.runPhase','')
         WHERE kind='agent' AND id=?",
        [state, error, agent],
    )?;
    Ok(())
}

fn running_phase(
    db: &Connection,
    agent: &str,
    phase: &str,
    retry: Option<ModelRetry>,
) -> Result<()> {
    db.execute(
        "UPDATE conversations SET data=json_set(data,'$.runPhase',?,'$.runRetry',json(?))
         WHERE kind='agent' AND id=? AND state='running'",
        params![phase, retry.map(|info| json!(info)), agent],
    )?;
    Ok(())
}

pub struct Completion {
    endpoint: Arc<endpoint::Endpoint>,
    pub owner: Option<String>,
    share_agent: Option<String>,
    body: Value,
    context_window: usize,
    pub inputs: files::Inputs,
    used_calls: std::collections::HashSet<String>,
    uncertain: Vec<zentrale_engine::stream::Function>,
    checkpoint: Option<recovery::ModelStep>,
    input: String,
    humanizer: Option<Arc<tools::Grant>>,
    workspace: Option<workspace::Grant>,
    private_vm: Option<Arc<workspace::PrivateWorkspace>>,
    web_time: Option<String>,
    network: Network,
    private: bool,
}
impl Completion {
    pub fn new(
        endpoint: Arc<endpoint::Endpoint>,
        model: &str,
        level: &str,
        mut history: Vec<Value>,
        network: Network,
        private: bool,
    ) -> Self {
        history.retain(|entry| {
            entry["role"] != "assistant" || !stream::raw_tool_text(text(entry, "content"))
        });
        for item in &mut history {
            if item["role"] == "user"
                && item["content"]
                    .as_str()
                    .is_some_and(|text| text.trim().is_empty())
            {
                item["content"] = "[Attachment sent]".into();
            }
        }
        let visual = zentrale_engine::instructions::VISUAL;
        if let Some(system) = history
            .iter_mut()
            .take_while(|m| m["role"] == "system")
            .last()
        {
            system["content"] = format!("{}\n\n{visual}", text(system, "content")).into();
        } else {
            history.insert(0, json!({"role":"system","content":visual}));
        }
        let body = inference::body(&endpoint, model, level, history);
        Self {
            endpoint,
            owner: None,
            share_agent: None,
            body,
            context_window: context::DEFAULT_WINDOW,
            inputs: Default::default(),
            used_calls: Default::default(),
            uncertain: Vec::new(),
            checkpoint: None,
            input: String::new(),
            network,
            private,
            humanizer: None,
            workspace: None,
            private_vm: None,
            web_time: None,
        }
    }
    pub fn private_vm(&mut self, workspace: Arc<workspace::PrivateWorkspace>) {
        tools::declare_shell(&mut self.body["tools"], &[]);
        self.private_vm = Some(workspace);
    }

    pub fn enable_tools(&mut self, humanizer: Option<Arc<tools::Grant>>) {
        self.body["tools"] = tools::declarations(humanizer.is_some());
        self.body["parallel_tool_calls"] = false.into();
        self.humanizer = humanizer;
    }

    pub fn enable_web(&mut self, db: &Connection) -> Result<()> {
        let utc = iso(&timestamp(db)?);
        let messages = self.body["messages"]
            .as_array_mut()
            .ok_or(Error::Internal)?;
        let system = messages
            .iter_mut()
            .take_while(|message| message["role"] == "system")
            .last()
            .ok_or(Error::Internal)?;
        system["content"] = format!(
            "{}\n\nCurrent time at the start of this turn (UTC): {utc}.",
            text(system, "content")
        )
        .into();
        tools::declare_web(&mut self.body["tools"]);
        self.web_time = Some(utc);
        Ok(())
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
    app.turns.authorize(db, &user, &a)?;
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

fn prepare(app: &Service, agent: &str) -> Result<Option<(Completion, String)>> {
    let mut guard = app.store()?;
    let receipts = recovery::active(&mut guard, agent)?;
    let tx = guard.db.transaction()?;
    let a = authorized(app, &tx, agent)?;
    let workspace = match workspace::Grant::resolve(&tx, &a) {
        Ok(workspace) => workspace.filter(workspace::Grant::guest),
        Err(Error::Invalid(_) | Error::ActionRequired(_)) => None,
        Err(error) => return Err(error),
    };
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
        "SELECT json_object('id',id,'role',role,'content',data->>'content','attachments',data->'attachments',
            'active',EXISTS(SELECT 1 FROM work_queue i WHERE i.kind='agent_input' AND i.id=transcript.id AND i.parent_id=transcript.parent_id AND i.state='active'))
         FROM transcript WHERE kind='message' AND parent_id=? AND role IN ('user','assistant') ORDER BY created_at DESC,id DESC LIMIT 100",
        [agent],
    )?;
    let endpoint = app.turns.config.resolve(
        text(&a, "providerId"),
        text(&a, "nativeEndpoint"),
        Some(text(&a, "chatOwnerId")),
    )?;
    let inputs = files::hydrate(&tx, agent, &mut history, workspace.is_some())?;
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
    if workspace.is_none() {
        history.push(json!({"role":"system","content":"If a task needs a VM, ask the user to select a machine or pool."}));
    }
    history.reverse();
    let input = recovery::latest(&tx, agent)?;
    let humanizer = tools::permitted(&tx, &a)?;
    let saved = recovery::restore(&a, &input, &mut history, receipts, humanizer.is_some())?;
    let mut body = Completion::new(
        endpoint,
        text(&a, "modelId"),
        text(&a, "reasoningLevel"),
        history,
        Network::read(&a, "requireVpn")?,
        false,
    );
    body.owner = Some(text(&a, "chatOwnerId").into());
    body.inputs = inputs;
    body.input = input;
    body.used_calls = saved.calls;
    body.uncertain = saved.uncertain;
    body.enable_tools(humanizer);
    body.enable_web(&tx)?;
    if !domainshare::available(&tx, text(&a, "chatOwnerId"))?.is_empty() {
        tools::shares::declare(&mut body.body["tools"]);
        body.share_agent = Some(agent.into());
    }
    if workspace.is_some() {
        let sources = a["repositories"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| text(entry, "url").to_owned())
            .collect::<Vec<_>>();
        tools::declare_shell(&mut body.body["tools"], &sources);
    }
    body.workspace = workspace;
    body.context_window = context::model_window(&tx, text(&a, "providerId"), text(&a, "modelId"))?;
    let model_name = models::response_name(&tx, text(&a, "providerId"), text(&a, "modelId"))?;
    status(&tx, agent, "running", "")?;
    tx.commit()?;
    body.checkpoint = recovery::model_step(&mut guard, &a, agent, &body.input, &body.used_calls)?;
    app.changed.send_replace(());
    Ok(Some((body, model_name)))
}

async fn run(
    app: &App,
    agent: &str,
    generation: u64,
    signals: &mut watch::Receiver<u64>,
) -> Result<bool> {
    let mut permissions = app.permissions.subscribe();
    let Some((body, model_name)) = blocking({
        let (app, agent) = (app.clone(), agent.to_owned());
        move || prepare(&app, &agent)
    })
    .await?
    else {
        return Ok(false);
    };
    let brand = body.endpoint.brand();
    if *signals.borrow() != generation {
        return Ok(true);
    }
    let mut response = id()?;
    let humanizer = body.humanizer.clone();
    let input = body.input.clone();
    let endpoint = body.endpoint.clone();
    let workspace = body.workspace.clone();
    let in_use = std::sync::atomic::AtomicBool::new(false);
    let result = {
        let request = infer(
            app,
            body,
            &in_use,
            |update| {
                match update {
                    Update::Preview(visible) => publish(
                        app,
                        agent,
                        &response,
                        &model_name,
                        brand,
                        Live::Answer(visible),
                    ),
                    Update::Thinking(text) => publish(
                        app,
                        agent,
                        &response,
                        &model_name,
                        brand,
                        Live::Thinking(text),
                    ),
                    Update::Retry(info) => {
                        publish(app, agent, &response, &model_name, brand, Live::Cancelled);
                        running_phase(&app.store()?.db, agent, "retrying_turn", Some(info))?;
                        app.changed.send_replace(());
                    }
                    Update::Resuming => {
                        response = id()?;
                        running_phase(&app.store()?.db, agent, "", None)?;
                        app.changed.send_replace(());
                    }
                    Update::VmStarting => {
                        running_phase(&app.store()?.db, agent, "starting_vm", None)?;
                        app.changed.send_replace(());
                    }
                    Update::Next => {
                        running_phase(&app.store()?.db, agent, "", None)?;
                        publish(app, agent, &response, &model_name, brand, Live::Cancelled);
                        response = id()?;
                    }
                }
                Ok(())
            },
            |entry| {
                let (app, agent, model, input) = (
                    app.clone(),
                    agent.to_owned(),
                    humanizer.clone(),
                    input.clone(),
                );
                blocking(move || record(&app, &agent, &input, &id()?, entry, model.as_deref()))
            },
        );
        tokio::pin!(request);
        loop {
            tokio::select! {
                biased;
                _=signals.changed()=>if *signals.borrow()!=generation{break Ok(None)},
                _=permissions.changed()=>{
                    if !app.turns.config.active(&endpoint){ break Err("Die Modellverbindung wurde geändert.".into()) }
                    let(app,agent)=(app.clone(),agent.to_owned());
                    let model=humanizer.clone();
                    let grant=workspace.clone().filter(|_| in_use.load(std::sync::atomic::Ordering::Relaxed));
                    if let Err(cause)=blocking(move ||{
                        let store=app.store()?;
                        if let Some(grant)=grant{grant.check(&store.db)?}
                        access(&app,&store.db,&agent,model.as_deref())
                    }).await {
                        break Err(cause)
                    }
                }
                result=&mut request=>break result.map(Some),
            }
        }
    };
    let Ok(Some(reply)) = result else {
        publish(app, agent, &response, &model_name, brand, Live::Cancelled);
        return result.map(|_| true);
    };
    let (app, agent) = (app.clone(), agent.to_string());
    blocking(move || {
        let complete = record(
            &app,
            &agent,
            &input,
            &response,
            Record::Final {
                text: reply,
                model_name: model_name.clone(),
                brand,
            },
            humanizer.as_deref(),
        );
        publish(
            &app,
            &agent,
            &response,
            &model_name,
            brand,
            if matches!(complete, Ok(true)) {
                Live::Done
            } else {
                Live::Cancelled
            },
        );
        complete
    })
    .await
}

fn access(
    app: &Service,
    db: &Connection,
    agent: &str,
    humanizer: Option<&tools::Grant>,
) -> Result<Value> {
    let a = authorized(app, db, agent)?;
    if humanizer.is_some() && tools::permitted(db, &a)?.as_deref() != humanizer {
        return Err("Die Humanizer-Freigabe wurde geändert.".into());
    }
    Ok(a)
}

pub enum Record {
    Usage(Value),
    Model(Value, recovery::ModelStep),
    ToolStarted(zentrale_engine::stream::Function),
    Tool(tools::Activity, Option<recovery::Output>),
    Final {
        text: Option<String>,
        model_name: String,
        brand: &'static str,
    },
}
fn record(
    app: &Service,
    agent: &str,
    input: &str,
    response: &str,
    entry: Record,
    humanizer: Option<&tools::Grant>,
) -> Result<bool> {
    let mut store = app.store()?;
    let ready=store.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM work_queue WHERE parent_id=?1 AND id=?2 AND kind='agent_input' AND state='active')
            AND NOT EXISTS(SELECT 1 FROM work_queue WHERE parent_id=?1 AND kind='agent_input' AND state='pending')",
        [agent,input],|r|r.get::<_,bool>(0))?;
    if !ready {
        return Ok(false);
    }
    let chat = access(app, &store.db, agent, humanizer)?;
    let (entry, journal) = match entry {
        Record::Model(usage, step) => (
            Record::Usage(usage),
            Some(recovery::Write::prepare(
                &mut store,
                agent,
                input,
                recovery::Change::Model(step, &chat),
            )?),
        ),
        Record::ToolStarted(function) => {
            let write = recovery::Write::prepare(
                &mut store,
                agent,
                input,
                recovery::Change::Start(function, &chat),
            )?;
            write.commit(&store.db)?;
            return Ok(true);
        }
        Record::Tool(activity, Some(output)) => {
            let write = recovery::Write::prepare(
                &mut store,
                agent,
                input,
                recovery::Change::Finish(output),
            )?;
            (Record::Tool(activity, None), Some(write))
        }
        entry => (entry, None),
    };
    let tx = store.db.transaction()?;
    let at = timestamp(&tx)?;
    let mut message = json!({"id":response,"agentId":agent,"createdAt":iso(&at)});
    match entry {
        Record::Usage(entry) => {
            usage::save(&tx, agent, response, entry, &at)?;
            if let Some(write) = journal {
                write.commit(&tx)?;
            }
            tx.commit()?;
            app.changed.send_replace(());
            return Ok(true);
        }
        Record::Tool(activity, _) => activity.attach(&tx, agent, &mut message)?,
        Record::ToolStarted(_) | Record::Model(_, _) => return Err(Error::Internal),
        Record::Final { text: None, .. } => {
            return Err(
                "Das Modell hat keine vollständige Antwort geliefert. Bitte erneut versuchen."
                    .into(),
            );
        }
        Record::Final {
            text: Some(text),
            model_name,
            brand,
        } => {
            message["role"] = "assistant".into();
            message["content"] = text.into();
            message["modelName"] = model_name.into();
            message["providerBrand"] = brand.into();
            // Steering stays in the same turn. A manual retry starts a new
            // attempt, so don't include time spent waiting for a user click.
            let duration: Option<i64> = tx.query_row(
                "SELECT CAST(round(1000 * (unixepoch(?2,'subsec') -
                    min(unixepoch(coalesce(data->>'resumedAt',data->>'deliveredAt'),'subsec')))) AS INTEGER)
                 FROM work_queue WHERE parent_id=?1 AND kind='agent_input'
                    AND state='active' AND data->>'deliveredAt'<>?3",
                (agent, &at, chat::ZERO),
                |row| row.get(0),
            )?;
            if let Some(duration) = duration.filter(|&millis| millis >= 0) {
                message["durationMillis"] = duration.into();
            }
            status(&tx, agent, "idle", "")?;
            recovery::clear_completed(&tx, agent)?;
            tx.execute(
                "UPDATE work_queue SET data=json_set(data,'$.status','completed')
                WHERE parent_id=? AND kind='agent_input' AND state='active'",
                [agent],
            )?;
        }
    }
    tx.execute(
        "INSERT INTO transcript(kind,id,parent_id,data,created_at) VALUES('message',?,?,?,?)",
        params![response, agent, message, at],
    )?;
    if let Some(write) = journal {
        write.commit(&tx)?;
    }
    tx.commit()?;
    app.changed.send_replace(());
    Ok(true)
}
enum Live<'a> {
    Answer(&'a str),
    Thinking(&'a str),
    Done,
    Cancelled,
}

fn publish(app: &Service, agent: &str, id: &str, model_name: &str, brand: &str, update: Live<'_>) {
    let (body, thinking, state) = match update {
        Live::Answer(body) => (body, "", "running"),
        Live::Thinking(thinking) => ("", thinking, "running"),
        Live::Done => ("", "", "done"),
        Live::Cancelled => ("", "", "cancelled"),
    };
    let frame = json!({"id":id,"agentId":agent,"modelName":model_name,"providerBrand":brand,"text":body,"thinking":thinking,"revision":body.len(),"snapshot":true,"status":state});
    let _ = app.live.send((
        agent.to_owned(),
        json!({"type":"response","data":frame.to_string()}).to_string(),
    ));
}

pub enum Update<'a> {
    Preview(&'a str),
    Thinking(&'a str),
    Retry(ModelRetry),
    Resuming,
    VmStarting,
    Next,
}

/// Every conversation uses the same retry schedule. The caller owns the
/// future so steering, cancellation and logout also drop the child process.
pub async fn infer<F: Future<Output = Result<bool>>>(
    app: &App,
    mut request: Completion,
    in_use: &std::sync::atomic::AtomicBool,
    mut notify: impl FnMut(Update<'_>) -> Result<()>,
    mut record: impl FnMut(Record) -> F,
) -> Result<Option<String>> {
    let mut goose = None;
    let mut worker: Option<vm_worker::Session> = None;
    let mut pending = VecDeque::new();
    let mut web_pages = tools::fetch::Cache::default();
    match request.checkpoint.take() {
        Some(recovery::ModelStep::Answer(text)) => return Ok(Some(text)),
        Some(recovery::ModelStep::Calls(functions)) if !functions.is_empty() => {
            let calls = functions
                .into_iter()
                .map(|function| tools::Call::parse(function, &request.body["tools"]))
                .collect::<Result<Vec<_>>>()?;
            enqueue_calls(&mut request, &mut pending, calls)?;
        }
        _ => {}
    }
    loop {
        let mut agent = if let Some(agent) = goose.take() {
            agent
        } else {
            retry_operation(&mut notify, || goose::Agent::start(&request.body["tools"]))
                .await?
                .0
        };
        if pending.is_empty() {
            let messages = request.body["messages"]
                .as_array_mut()
                .ok_or(Error::Internal)?;
            // Reserve room for instructions and the reply. A UTF-8 byte per
            // token is conservative for typical tool results.
            context::fit(messages, request.context_window / 2);
            let next = {
                let model = model_step(app, &mut request, "chat", &mut notify, &mut record);
                tokio::pin!(model);
                tokio::select! {
                    _ = async {
                        if let Some(worker) = &mut worker { worker.closed().await }
                        else { std::future::pending().await }
                    } => {
                        // This request already has the results of completed tools.
                        // A VM lease ending here does not invalidate the response.
                        worker = None;
                        model.await?
                    },
                    result = &mut model => result?,
                }
            };
            match next {
                None => return Ok(None),
                Some(Step::Truncated) => {
                    return Err("Die Antwort hat die maximale Ausgabelänge erreicht.".into());
                }
                Some(Step::Text(text)) => {
                    let close = async {
                        if let Some(worker) = worker {
                            worker.close().await;
                        }
                    };
                    if request.private {
                        let _ = tokio::join!(close, agent.finish(&text));
                    } else {
                        // The verified answer is already durable. Closing a worker
                        // or Goose must not delay publishing it to the conversation.
                        let finish = text.clone();
                        tokio::spawn(async move {
                            let _ = tokio::join!(close, agent.finish(&finish));
                        });
                    }
                    return Ok(Some(text));
                }
                Some(Step::Calls(calls)) => {
                    enqueue_calls(&mut request, &mut pending, calls)?;
                }
            }
        }
        let call = pending.pop_front().ok_or(Error::Internal)?;
        let f = call.function;
        request.used_calls.insert(f.id.clone());
        let (invocation, dispatch_error) = match call.job {
            tools::Job::Rejected(why) => {
                if !request.private {
                    eprintln!(
                        "model tool rejected: arguments do not match {} (provider: {})",
                        f.name,
                        request.endpoint.kind()
                    );
                }
                (None, Some(Error::Invalid(why)))
            }
            _ => match agent.dispatch(&f.name, &f.arguments).await {
                Ok(invocation) => (Some(invocation), None),
                Err(error) => (None, Some(error)),
            },
        };
        let replay = request.uncertain.iter().any(|previous| {
            previous.name == f.name
                && (previous.arguments == f.arguments
                    || serde_json::from_str::<Value>(&previous.arguments).ok()
                        == serde_json::from_str::<Value>(&f.arguments).ok()
                    || matches!(&call.job, tools::Job::Shell(command) if
                        command.overlaps(&previous.arguments)))
        });
        let mut unavailable =
            dispatch_error.or(replay.then_some(Error::ActionRequired(recovery::UNCERTAIN)));
        let clock = request.web_time.as_deref().filter(|_| {
            worker.is_none()
                && matches!(&call.job, tools::Job::Shell(command) if command.clock_only())
        });
        if unavailable.is_none()
            && worker.is_none()
            && clock.is_none()
            && matches!(
                call.job,
                tools::Job::Shell(_) | tools::Job::DeliverWorkspace(_)
            )
        {
            in_use.store(true, std::sync::atomic::Ordering::Relaxed);
            match open_worker(app, &request, &mut notify).await {
                Ok(session) => worker = Some(session),
                Err(Error::Session) => return Err(Error::Session),
                Err(error) => unavailable = Some(error),
            }
        }
        notify(Update::Next)?;
        if !request.private && !record(Record::ToolStarted(f.clone())).await? {
            return Ok(None);
        }
        let mut confirmed = true;
        let (output, activity) = if let Some(error) = unavailable {
            match call.job {
                tools::Job::Shell(command) => {
                    tools::Activity::shell(&command, json!({"error":error.message()}))
                }
                _ => tools::Activity::failed(&f.name, json!({}), error.message()),
            }
        } else {
            match call.job {
                tools::Job::Rejected(_) => return Err(Error::Internal),
                tools::Job::Deliver(file) => tools::Activity::deliver(file),
                tools::Job::DeliverWorkspace(file) => {
                    match worker
                        .as_mut()
                        .ok_or(Error::Internal)?
                        .file(&f.arguments)
                        .await
                    {
                        Ok(Some(bytes)) => tools::Activity::deliver(tools::delivery::File {
                            name: file.name,
                            bytes,
                        }),
                        Ok(None) => tools::Activity::delivery_error(
                            &file.name,
                            "Cannot read this workspace file. Use a regular file up to 25 MiB without symlinks.",
                        ),
                        Err(_) => {
                            worker = None;
                            tools::Activity::delivery_error(
                                &file.name,
                                "The VM disconnected during the transfer. Try delivering the file again.",
                            )
                        }
                    }
                }
                tools::Job::Shell(command) => {
                    let output = if let Some(utc) = clock {
                        json!({"error":"The current UTC time is available in currentTimeUtc.","currentTimeUtc":utc})
                    } else {
                        match worker
                            .as_mut()
                            .ok_or(Error::Internal)?
                            .execute(&command, &f.arguments)
                            .await
                        {
                            Ok(output) => output,
                            Err(error) => {
                                worker = None;
                                confirmed = false;
                                request.uncertain.push(f.clone());
                                let reason = match error {
                                    Error::Invalid(vm_worker::REPORT_TIMEOUT) => {
                                        vm_worker::REPORT_TIMEOUT
                                    }
                                    _ => {
                                        "Die Verbindung zur MicroVM wurde vor der Bestätigung des Ergebnisses unterbrochen."
                                    }
                                };
                                json!({"error":reason,"recovery":recovery::UNCERTAIN})
                            }
                        }
                    };
                    tools::Activity::shell(&command, output)
                }
                tools::Job::Search(query) => {
                    let found =
                        tools::search::execute(app, request.network, &query, &mut web_pages).await;
                    tools::Activity::searched(&query, found)
                }
                tools::Job::Fetch(call) => {
                    let pages = web_pages.execute(app, request.network, &call).await;
                    tools::Activity::fetched(&call, pages)
                }
                tools::Job::Share(call) => {
                    call.execute(app, request.share_agent.as_deref(), request.network)
                        .await
                }
                tools::Job::Rewrite(texts) => {
                    let passages = texts.len();
                    match rewrite::run(app, &request, texts, &mut record).await {
                        Ok(Some(results)) => tools::Activity::rewritten(results),
                        Ok(None) => return Ok(None),
                        Err(Error::Session) => return Err(Error::Session),
                        Err(error) => tools::Activity::failed(
                            &f.name,
                            json!({"passages":passages}),
                            error.message(),
                        ),
                    }
                }
            }
        };
        let output = output.to_string();
        let receipt = (!request.private && confirmed).then(|| recovery::Output {
            id: f.id.clone(),
            content: output.clone(),
        });
        if !record(Record::Tool(activity, receipt)).await? {
            return Ok(None);
        }
        if let Some(invocation) = invocation
            && agent.resume(invocation).await.is_ok()
        {
            goose = Some(agent);
        }
        let messages = request.body["messages"]
            .as_array_mut()
            .ok_or(Error::Internal)?;
        messages.push(recovery::tool_result(&f, output));
    }
}

fn enqueue_calls(
    request: &mut Completion,
    pending: &mut VecDeque<tools::Call>,
    calls: Vec<tools::Call>,
) -> Result<()> {
    let message = recovery::invocations(calls.iter().map(|call| &call.function));
    request.body["messages"]
        .as_array_mut()
        .ok_or(Error::Internal)?
        .push(message);
    pending.extend(calls);
    Ok(())
}

/// A side question is a read-only model request. It has no tools or worker.
pub async fn answer<F: Future<Output = Result<bool>>>(
    app: &App,
    mut request: Completion,
    notify: impl FnMut(Update<'_>) -> Result<()>,
    mut record: impl FnMut(Record) -> F,
) -> Result<Option<String>> {
    match model_step(app, &mut request, "chat", notify, &mut record).await? {
        Some(Step::Text(text)) => Ok(Some(text)),
        Some(Step::Truncated) => Err("Die Antwort hat die maximale Ausgabelänge erreicht.".into()),
        _ => Ok(None),
    }
}

async fn open_worker(
    app: &App,
    request: &Completion,
    notify: &mut impl FnMut(Update<'_>) -> Result<()>,
) -> Result<vm_worker::Session> {
    if request.private_vm.is_none() && request.workspace.is_none() {
        return Err(Error::ActionRequired(workspace::VM_REQUIRED));
    }
    notify(Update::VmStarting)?;
    let worker = if let Some(machine) = &request.private_vm {
        machine.start(app, request.network).await?
    } else {
        request
            .workspace
            .as_ref()
            .ok_or(Error::ActionRequired(workspace::VM_REQUIRED))?
            .worker(app)
            .await?
    };
    vm_worker::Session::start(worker, &request.inputs).await
}

async fn retry_operation<T, F: Future<Output = Result<T>>>(
    mut notify: impl FnMut(Update<'_>) -> Result<()>,
    mut operation: impl FnMut() -> F,
) -> Result<(T, usize)> {
    // Keep retries of a single provider operation independent of outbox
    // redelivery and VM cleanup. Missing evidence never bypasses verification.
    const DELAYS: [u32; 2] = [4, 8];
    let mut delays = DELAYS.into_iter();
    let mut attempts = 0;
    loop {
        attempts += 1;
        match operation().await {
            Ok(value) => return Ok((value, attempts)),
            Err(error @ (Error::Invalid(_) | Error::EvidenceUnavailable)) => {
                let Some(delay_seconds) = delays.next() else {
                    return Err(error);
                };
                let delay = Duration::from_secs(delay_seconds.into());
                let retry_at = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    + delay;
                notify(Update::Retry(ModelRetry {
                    reason: error.message().into(),
                    attempt: attempts + 1,
                    max_attempts: DELAYS.len() + 1,
                    delay_seconds,
                    retry_at_millis: retry_at.as_millis() as u64,
                }))?;
                tokio::time::sleep(delay).await;
                notify(Update::Resuming)?;
            }
            Err(error) => return Err(error),
        }
    }
}

enum Step {
    Truncated,
    Text(String),
    Calls(Vec<tools::Call>),
}

async fn model_step<F: Future<Output = Result<bool>>>(
    app: &App,
    request: &mut Completion,
    purpose: &str,
    notify: impl FnMut(Update<'_>) -> Result<()>,
    record: &mut impl FnMut(Record) -> F,
) -> Result<Option<Step>> {
    let runner = &app.turns;
    // A conservative byte estimate covers text, tool schemas and tool results.
    // The local guard stays alive through settlement and drops on cancellation.
    let mut _hold = None;
    let mut rates = Default::default();
    let mut personal = None;
    if let Some(owner) = request.owner.clone() {
        request
            .body
            .as_object_mut()
            .unwrap()
            .remove("max_completion_tokens");
        let endpoint = request.endpoint.clone();
        let model = text(&request.body, "model").to_owned();
        let size = serde_json::to_vec(&request.body)
            .map_err(|_| Error::Internal)?
            .len() as i64;
        let app = app.clone();
        let (price, reservation, credential) = blocking(move || {
            let mut store = app.store()?;
            let budget = &app.turns.budget;
            let price = budget.rates(&store.db, &endpoint.provider, &model)?;
            let credential = if endpoint.chatgpt() {
                None
            } else {
                endpoint::personal::key(&mut store, &endpoint, &owner)?
            };
            Ok((
                price,
                budget.hold(&store.db, &owner, price, size)?,
                credential,
            ))
        })
        .await?;
        rates = price;
        personal = credential;
        if let Some((hold, output)) = reservation {
            _hold = Some(hold);
            request.body["max_completion_tokens"] = output.into();
        }
    }
    let started = tokio::time::Instant::now();
    // Retry notices and incremental text share the same progress callback.
    let progress = Mutex::new(notify);
    let notify = |event: Update<'_>| progress.lock().map_err(|_| Error::Internal)?(event);
    let call = || async {
        if !runner.config.active(&request.endpoint) {
            return Err(Error::ActionRequired(
                "Die Modellverbindung wurde geändert.",
            ));
        }
        if request.network == Network::Vpn && !vpn::available(request.private).await {
            return Err("Die VPN-Verbindung ist derzeit nicht verfügbar.".into());
        }
        let access = if request.endpoint.chatgpt() {
            Some(crate::chatgpt::access(app, &request.endpoint, request.network).await?)
        } else {
            None
        };
        let attempt_started = tokio::time::Instant::now();
        // Record only elapsed times. SDK progress and hidden reasoning never
        // enter the transcript or the usage diagnostics.
        let elapsed = || started.elapsed().as_millis() as u64;
        let mut phases = json!({});
        let mut first_answer = None;
        let wire = inference::call(
            &runner.routes,
            inference::Request {
                endpoint: &request.endpoint,
                body: &request.body,
                key: access.as_ref().or(personal.as_ref()).map(|s| s.as_str()),
                network: request.network,
                private: request.private,
                collateral: &app.collateral,
            },
            |phase| {
                let key = match phase {
                    verified::Phase::Setup => return,
                    verified::Phase::Request => "requestStartMillis",
                    verified::Phase::Stream => "streamStartMillis",
                    verified::Phase::Verification => "verificationStartMillis",
                };
                if phases[key].is_null() {
                    phases[key] = elapsed().into();
                }
            },
            |update| match update {
                Update::Preview(text) => {
                    let preview = stream::visible_preview(text);
                    if preview.is_empty() {
                        Ok(())
                    } else {
                        first_answer.get_or_insert_with(elapsed);
                        notify(Update::Preview(preview))
                    }
                }
                _ => notify(update),
            },
        )
        .await
        .map_err(|failure| {
            if !request.private {
                eprintln!(
                    "model request failed: {failure:?} (provider: {}, elapsed_ms: {})",
                    request.endpoint.kind(),
                    attempt_started.elapsed().as_millis()
                );
            }
            failure.into_error()
        })?;
        let (step, mut counters) =
            finish(request, purpose, &wire.result, wire.functions).map_err(|failure| {
                if !request.private {
                    eprintln!(
                        "model reply rejected: {} (provider: {}, elapsed_ms: {})",
                        failure.diagnostic(),
                        request.endpoint.kind(),
                        attempt_started.elapsed().as_millis()
                    );
                }
                Error::from(failure.message())
            })?;
        if let Some(first) = first_answer {
            counters["firstAnswerMillis"] = first.into();
        }
        for (key, value) in phases.as_object().unwrap() {
            counters[key] = value.clone();
        }
        Ok((step, counters))
    };
    let ((step, mut counters), attempts) = if purpose == "chat" {
        retry_operation(notify, call).await?
    } else {
        // A model call inside a tool returns its failure to the agent.
        (call().await?, 1)
    };
    budget::Budget::price(rates, &mut counters);
    counters["durationMillis"] = (started.elapsed().as_millis() as u64).into();
    counters["attemptCount"] = attempts.into();
    counters["reasoningLevel"] = request.body["reasoning_effort"].clone();
    let checkpoint = if purpose == "chat" && !request.private && !request.input.is_empty() {
        match &step {
            Step::Text(text) => Some(recovery::ModelStep::Answer(text.clone())),
            Step::Calls(calls) => Some(recovery::ModelStep::Calls(
                calls.iter().map(|call| call.function.clone()).collect(),
            )),
            Step::Truncated => None,
        }
    } else {
        None
    };
    let Some(checkpoint) = checkpoint else {
        return Ok(record(Record::Usage(counters)).await?.then_some(step));
    };
    loop {
        match record(Record::Model(counters.clone(), checkpoint.clone())).await {
            Err(Error::StorageBusy) => tokio::time::sleep(Duration::from_secs(1)).await,
            result => return Ok(result?.then_some(step)),
        }
    }
}

#[derive(Debug)]
enum ReplyProblem {
    Envelope,
    EmptyText,
    RawToolText,
    ToolEncoding(FunctionError),
    DuplicateCallId,
    UndeclaredTool,
}

impl ReplyProblem {
    fn message(&self) -> &'static str {
        match self {
            Self::Envelope | Self::EmptyText => inference::Failure::Invalid.message(),
            _ => {
                "Das Modell konnte den Werkzeugschritt nicht abschließen. Versuche es erneut oder wähle ein anderes Modell."
            }
        }
    }

    fn diagnostic(&self) -> String {
        match self {
            Self::ToolEncoding(cause) => format!("tool call encoding: {cause:?}"),
            _ => format!("{self:?}"),
        }
    }
}

fn finish(
    request: &Completion,
    purpose: &str,
    result: &Value,
    functions: std::result::Result<Vec<Function>, FunctionError>,
) -> std::result::Result<(Step, Value), ReplyProblem> {
    let reply = Protocol::Chat
        .reply(result)
        .map_err(|_| ReplyProblem::Envelope)?;
    let body = &request.body;
    let counters = usage::counters(&request.endpoint.provider, &body["model"], purpose, &reply);
    if reply["truncated"] == true {
        return Ok((Step::Truncated, counters));
    }
    let reply_text = text(&reply, "text");
    let raw = stream::raw_tool_text(reply_text);
    let mut functions = match functions {
        Err(FunctionError::EmptyBatch) if raw => Vec::new(),
        other => other.map_err(ReplyProblem::ToolEncoding)?,
    };
    if functions.is_empty() && raw {
        if !matches!(
            text(&result["choices"][0], "finish_reason"),
            "stop" | "tool_calls"
        ) || reply["refused"] == true
            || reply_text.len() > 1_000_000
        {
            return Err(ReplyProblem::RawToolText);
        }
        let raw = stream::raw_calls(reply_text).ok_or(ReplyProblem::RawToolText)?;
        for (name, arguments) in raw {
            functions.push(Function {
                id: id().map_err(|_| ReplyProblem::Envelope)?,
                name,
                arguments,
            });
        }
    }
    if reply["unexpectedToolCall"] == true || !functions.is_empty() {
        if functions.is_empty() {
            return Err(ReplyProblem::ToolEncoding(FunctionError::EmptyBatch));
        }
        let mut ids = HashSet::new();
        if functions
            .iter()
            .any(|f| request.used_calls.contains(&f.id) || !ids.insert(&f.id))
        {
            return Err(ReplyProblem::DuplicateCallId);
        }
        return functions
            .into_iter()
            .map(|function| tools::Call::parse(function, &body["tools"]))
            .collect::<Result<Vec<_>>>()
            .map(|calls| (Step::Calls(calls), counters))
            .map_err(|_| ReplyProblem::UndeclaredTool);
    }
    if reply_text.len() > 1_000_000 || reply_text.trim().is_empty() {
        return Err(ReplyProblem::EmptyText);
    }
    Ok((Step::Text(reply_text.to_owned()), counters))
}

#[cfg(test)]
mod retry_tests {
    use super::*;

    #[test]
    fn manual_retry_keeps_the_receipt_and_does_not_interrupt_a_second_time() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            r#"CREATE TABLE conversations(kind,id,data);
               CREATE TABLE work_queue(kind,parent_id,id,data,state AS (data->>'status'));
               INSERT INTO conversations VALUES('agent','a','{"status":"error","error":"failure"}');
               INSERT INTO work_queue VALUES('agent_input','a','r',
                 '{"status":"blocked","deliveredAt":"2027-01-01","attachmentIds":["pdf"]}');"#,
        )
        .unwrap();
        assert!(!control(&db, "a", "resumeInputs", "stale").unwrap());
        assert!(control(&db, "a", "resumeInputs", "r").unwrap());
        let resumed: bool = db.query_row(
            "SELECT data->>'deliveredAt'='2027-01-01' AND data->>'resumedAt' IS NOT NULL FROM work_queue",
            [], |row| row.get(0)
        ).unwrap();
        assert!(resumed);
        status(&db, "a", "running", "").unwrap();
        assert!(!control(&db, "a", "resumeInputs", "r").unwrap());
        let row: (String, String, String) = db
            .query_row(
                "SELECT state,work_queue.data->>'$.attachmentIds[0]',conversations.data->>'status'
             FROM work_queue,conversations",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, ("active".into(), "pdf".into(), "running".into()));
    }

    #[tokio::test(start_paused = true)]
    async fn repeated_outages_stop_after_two_visible_waits() {
        for failure in [
            inference::Failure::Http(502),
            inference::Failure::Http(429),
            inference::Failure::EvidenceUnavailable,
        ] {
            let start = tokio::time::Instant::now();
            let mut attempts = 0;
            let mut updates = Vec::new();
            let result = retry_operation(
                |update| {
                    match update {
                        Update::Retry(info) => {
                            assert_eq!(info.reason, failure.message());
                            assert_eq!(info.max_attempts, 3);
                            updates.push((info.attempt, info.delay_seconds));
                        }
                        Update::Resuming => updates.push((0, 0)),
                        _ => panic!("unexpected update"),
                    }
                    Ok(())
                },
                || {
                    attempts += 1;
                    std::future::ready(Err::<(), _>(failure.into_error()))
                },
            )
            .await;
            assert_eq!(result.unwrap_err().message(), failure.message());
            assert_eq!(attempts, 3);
            assert_eq!(updates, [(2, 4), (0, 0), (3, 8), (0, 0)]);
            assert_eq!(start.elapsed(), Duration::from_secs(12));
        }
    }

    #[tokio::test]
    async fn oversized_request_stops_immediately_with_advice() {
        let result = retry_operation(
            |_| panic!("unexpected retry"),
            || std::future::ready(Err::<(), _>(inference::Failure::Http(413).into_error())),
        )
        .await;
        let error = result.unwrap_err().message();
        assert!(error.contains("413") && error.contains("Kürze die Nachricht"));
    }
}
