//! One socket owns its complete state and the in-flight model request.
//! On disconnect the future and transport are dropped together. There are
//! no durable receipts, background jobs, account memories or transcript writes.
use super::*;
use axum::extract::ws::CloseFrame;
use std::{collections::HashSet, pin::Pin};
use tokio::{sync::mpsc, time::Instant};
use turns::{Completion, Update};
use zentrale_engine::{effort, receipt, seed};

struct Access {
    token: String,
    account: String,
    source: Option<String>,
}
impl Access {
    fn check(&self, app: &Service, db: &Connection) -> Result<Option<Value>> {
        let user = app
            .account(db, &self.token)?
            .filter(|u| u["id"] == self.account)
            .ok_or(Error::Session)?;
        app.turns.account_allowed(&user)?;
        let Some(agent) = &self.source else {
            return Ok(None);
        };
        let (a, permission, archived, _) = chat::header(db, &self.account, agent, "")?;
        if permission != "owner" || archived {
            return Err(chat::GONE.into());
        }
        app.turns.allowed(db, &user, &a)?;
        Ok(Some(a))
    }
    async fn validate(self: &Arc<Self>, app: &App, vpn: bool, model: &str) -> Result<()> {
        let (app, a, model) = (app.clone(), self.clone(), model.to_owned());
        blocking(move || {
            let state = app.store()?;
            let chat = a.check(&app, &state.db)?;
            if chat.is_some_and(|agent| {
                (agent["requireVpn"] == true) != vpn || agent["modelId"] != model
            }) {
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
    let (access, mut chat) = blocking({
        let app = app.clone();
        move || {
            let store = app.store()?;
            let user = app.require(&store.db, &headers)?;
            let access = Arc::new(Access {
                token: accounts::cookie(&headers),
                account: text(&user, "id").into(),
                source,
            });
            let agent = access.check(&app, &store.db)?;
            let chat = if let Some(agent) = agent {
                let raw: String =
                    store
                        .db
                        .query_row(chat::seed(), [text(&agent, "id"), ""], |r| r.get(0))?;
                let context = seed::side("", "", &raw, 24 * 1024).ok_or(Error::Internal)?;
                let mut history = vec![
                    json!({"role":"system","content":context["params"]["developerInstructions"]}),
                ];
                history.extend(
                    context["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|m| json!({"role":m["role"],"content":m["content"][0]["text"]})),
                );
                Session::new(
                    text(&agent, "modelId"),
                    text(&agent, "reasoningLevel"),
                    history,
                    agent["requireVpn"] == true,
                    false,
                )
            } else {
                Session::new(&app.turns.private_model, "", vec![], true, true)
            };
            Ok((access, chat))
        }
    })
    .await?;
    Ok(ws
        .max_message_size(400_000)
        .max_frame_size(400_000)
        .on_upgrade(move |mut socket| async move {
            let (code, reason) = if chat.model.is_empty() {
                (4403, "unconfigured")
            } else if chat.private && !zentrale_worker::swap_disabled() {
                (4403, "swap")
            } else if chat.vpn && !vpn::available(chat.private).await {
                (4403, "vpn")
            } else {
                match chat.listen(&app, &access, &mut socket).await {
                    Err(Error::Session) => (4401, "expired"),
                    Err(_) => (4403, "closed"),
                    Ok(()) => (1000, ""),
                }
            };
            let _ = socket
                .send(Message::Close(Some(CloseFrame {
                    code,
                    reason: reason.into(),
                })))
                .await;
        }))
}

struct Session {
    model: String,
    effort: String,
    history: Vec<Value>,
    vpn: bool,
    private: bool,
    seen: HashSet<String>,
    active: String,
    pending: usize,
}
enum Action {
    Answer(Value),
    Run,
    Stop,
}
impl Session {
    fn new(model: &str, level: &str, history: Vec<Value>, vpn: bool, private: bool) -> Self {
        Self {
            model: model.into(),
            effort: effort::resolve("openai", model, "", level, false).into(),
            history,
            vpn,
            private,
            seen: HashSet::new(),
            active: String::new(),
            pending: 0,
        }
    }
    fn ready(&self) -> Value {
        if !self.private {
            return json!({"type":"ready","readOnly":true});
        }
        let levels: Vec<_> = effort::inferred("openai", &self.model)
            .split_whitespace()
            .collect();
        json!({"type":"ready","model":self.model,"providerKind":"openai","effort":self.effort,
            "levels":levels,"search":"off","vm":false})
    }
    fn accept(&mut self, frame: Value) -> Result<Action> {
        let kind = text(&frame, "type");
        let id = text(&frame, "id");
        let body = text(&frame, "text");
        let busy = !self.active.is_empty();
        match kind {
            "cancel" if self.private => return Ok(Action::Stop),
            "thinking" if self.private => {
                let level = effort::select("openai", &self.model, "", body, Some("default"), false);
                if let Ok(value) = level {
                    self.effort = value.into();
                }
                return Ok(Action::Answer(
                    json!({"type":"thinking","accepted":level.is_ok(),"effort":self.effort}),
                ));
            }
            "question" => {}
            "steer" if self.private => {}
            _ => return Err(Error::Session),
        }
        let valid = config::valid_id(id)
            && frame["file"].is_null()
            && self.seen.len() < 4096
            && if self.private {
                receipt::admit_private(id, body, "", -1, self.pending, 0)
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
        self.history.push(json!({"role":"user","content":body}));
        self.active = id.into();
        self.pending += 1;
        Ok(Action::Run)
    }
    fn finish(&mut self, reply: Option<&str>) -> Value {
        let id = std::mem::take(&mut self.active);
        let valid = reply.filter(|s| s.len() <= if self.private { 1_000_000 } else { 48_000 });
        if let Some(answer) = valid {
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
        match (self.private, valid) {
            (true, Some(text)) => json!({"type":"done","text":text}),
            (false, Some(text)) => json!({"type":"done","id":id,"text":text}),
            (true, None) => json!({"type":"error"}),
            (false, None) => json!({"type":"error","id":id,"error":"Keine vollständige Antwort."}),
        }
    }

    async fn listen(
        &mut self,
        app: &App,
        access: &Arc<Access>,
        socket: &mut WebSocket,
    ) -> Result<()> {
        let mut keys = identity::Temporary::default();
        let mut changes = app.changed.subscribe();
        let mut check = tokio::time::interval(Duration::from_secs(15));
        let mut activity = Instant::now();
        type InFlight = Pin<Box<dyn Future<Output = Result<Option<Value>>> + Send>>;
        let mut active: Option<InFlight> = None;
        let mut frames = mpsc::unbounded_channel::<Value>().1;
        send(socket, self.ready().to_string()).await?;
        loop {
            tokio::select! {
                _=changes.changed()=>access.validate(app,self.vpn,&self.model).await?,
                _=check.tick()=>{
                    if activity.elapsed()>=Duration::from_secs(1800){break}
                    access.validate(app,self.vpn,&self.model).await?;
                    if self.vpn && !vpn::available(self.private).await{break}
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
                    access.validate(app,self.vpn,&self.model).await?;
                    if self.vpn && !vpn::available(self.private).await{break}
                    if self.private && text(&frame,"type")=="ssh" {
                        let compatible=frame["compatible"]==true;
                        let (kept,answer)=blocking(move ||{
                            let answer=keys.keys(compatible).unwrap_or_else(|_|json!({"type":"ssh","key":"","accepted":false}));
                            Ok((keys,answer))
                        }).await?;
                        keys=kept;
                        send(socket,answer.to_string()).await?;
                        continue
                    }
                    let prior=self.active.clone();
                    match self.accept(frame)?{
                        Action::Answer(reply)=>send(socket,reply.to_string()).await?,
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
                            let request=Completion::new(&self.model,&self.effort,self.history.clone(),self.vpn,self.private);
                            let (app,id,private)=(app.clone(),self.active.clone(),self.private);
                            active=Some(Box::pin(async move{
                                let mut sent=0;
                                turns::infer(&app.turns,&request,|update|{
                                    let frame=match update{
                                        Update::Preview(text)=>{
                                            if !private&&text.len()>48_000{return Ok(())}
                                            let fragment=text.get(sent..).ok_or(Error::Internal)?;
                                            sent=text.len();
                                            json!({"type":if private{"preview"}else{"delta"},"id":id,"text":fragment})
                                        }
                                        Update::Retry=>{
                                            sent=0;
                                            if private{json!({"type":"retry"})}else{json!({"type":"reset","id":id,"text":""})}
                                        }
                                        Update::Resuming if private=>json!({"type":"resuming"}),
                                        Update::Resuming=>return Ok(())
                                    };
                                    tx.send(frame).map_err(|_|Error::Session)
                                }).await
                            }));
                        }
                    }
                }
                Some(frame)=frames.recv(),if active.is_some()=>{
                    send(socket,frame.to_string()).await?;
                }
                result=async{active.as_mut().unwrap().await},if active.is_some()=>{
                    active=None;
                    access.validate(app,self.vpn,&self.model).await?;
                    let reply=result?;
                    let end=self.finish(reply.as_ref().map(|r|text(r,"text")));
                    send(socket,end.to_string()).await?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_steering_stays_in_one_socket() {
        let mut chat = Session::new("gpt-5.3", "", vec![], true, true);
        assert!(chat.ready()["vm"] == false);
        for (kind, id) in [("question", "one"), ("steer", "two")] {
            let frame = json!({"type":kind,"id":id,"text":id});
            assert!(matches!(chat.accept(frame.clone()), Ok(Action::Run)));
            assert!(
                matches!(chat.accept(frame),Ok(Action::Answer(data)) if data["type"]=="rejected")
            );
        }
        assert_eq!(chat.history.len(), 2);
        assert_eq!(chat.finish(Some("done"))["text"], "done");
        assert_eq!(chat.history.len(), 3);
        assert!(
            matches!(chat.accept(json!({"type":"thinking","text":"low"})),Ok(Action::Answer(data)) if data["accepted"]==true)
        );
        chat.accept(json!({"type":"question","id":"lost","text":"interrupted"}))
            .unwrap();
        chat.finish(None);
        assert_eq!(chat.history.len(), 3);
        let fresh = Session::new("gpt-5.3", "", vec![], true, true);
        assert!(fresh.history.is_empty() && fresh.seen.is_empty());
    }
}
