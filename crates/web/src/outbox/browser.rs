use super::*;
use crate::browser::{Failure, post_as, receipt_id, window};
use std::{
    cell::{Ref, RefCell},
    rc::Rc,
};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;
use web_sys::{Storage, js_sys::Function};

pub const SUBMIT:&str="mutation($agentId:String!,$id:String!,$text:String!,$mode:String!,$attachmentIds:[String!]){
    submitInput(agentId:$agentId,id:$id,text:$text,mode:$mode,attachmentIds:$attachmentIds){id agentId}}";

#[derive(Clone, Copy)]
pub enum Update {
    Changed,
    Accepted,
    Offline,
    SignIn,
}

#[wasm_bindgen]
pub struct Outbox {
    account: String,
    items: Rc<RefCell<Vec<Outgoing>>>,
    notify: Rc<dyn Fn(Update)>,
}

fn storage(account: &str) -> Option<(Storage, String)> {
    if !valid_id(account) {
        return None;
    }
    Some((
        window().local_storage().ok()??,
        format!("zentrale:outgoing-inputs:{account}"),
    ))
}

fn load(store: &Storage, key: &str) -> Vec<Outgoing> {
    store
        .get_item(key)
        .ok()
        .flatten()
        .map(|v| restore(&v))
        .unwrap_or_default()
}

// Change just the affected receipts. Sending in another tab must not make
// this tab overwrite or reintroduce unrelated messages on its next save.
fn persist(account: &str, ids: &HashSet<&str>, items: &[Outgoing]) {
    let Some((store, key)) = storage(account) else {
        return;
    };
    let mut existing = load(&store, &key);
    existing.retain(|i| !ids.contains(i.id.as_str()));
    let saved: Vec<_> = existing
        .iter()
        .chain(
            items
                .iter()
                .filter(|i| i.status != Status::Accepted && ids.contains(i.id.as_str())),
        )
        .collect();
    if saved.is_empty() {
        let _ = store.remove_item(&key);
    } else if let Ok(raw) = serde_json::to_string(&saved) {
        let _ = store.set_item(&key, &raw);
    }
}

impl Default for Outbox {
    fn default() -> Self {
        Self::open("", |_| {})
    }
}

impl Outbox {
    pub fn open(account: &str, notify: impl Fn(Update) + 'static) -> Self {
        let saved = storage(account)
            .map(|(store, key)| load(&store, &key))
            .unwrap_or_default();
        Self {
            account: account.into(),
            items: Rc::new(RefCell::new(saved)),
            notify: Rc::new(notify),
        }
    }

    pub fn items(&self) -> Ref<'_, Vec<Outgoing>> {
        self.items.borrow()
    }

    pub fn send(
        &self,
        agent: &str,
        text: &str,
        mode: &str,
        attachments: Vec<Value>,
    ) -> Result<(), String> {
        let id = receipt_id()?;
        let item = Outgoing {
            id: id.clone(),
            agent_id: agent.into(),
            text: text.into(),
            mode: mode.into(),
            attachments,
            status: Status::Unconfirmed,
            error: String::new(),
            attempt: 0,
        };
        item.check()?;
        self.items.borrow_mut().push(item);
        self.retry(&id);
        Ok(())
    }

    pub fn acknowledge(&self, agent: &str, known: impl Iterator<Item = String>) {
        if self.items.borrow().is_empty() {
            return;
        }
        let known: HashSet<_> = known.collect();
        let mut items = self.items.borrow_mut();
        let mut removed = Vec::new();
        items.retain(|i| {
            if i.agent_id == agent && known.contains(&i.id) {
                removed.push(i.id.clone());
                false
            } else {
                true
            }
        });
        if !removed.is_empty() {
            persist(
                &self.account,
                &removed.iter().map(String::as_str).collect(),
                &items,
            );
            drop(items);
            (self.notify)(Update::Changed);
        }
    }
}

#[wasm_bindgen]
impl Outbox {
    #[wasm_bindgen(constructor)]
    pub fn new(account: &str, notify: Function) -> Self {
        Self::open(account, move |event| {
            let name = match event {
                Update::Changed => "changed",
                Update::Accepted => "accepted",
                Update::Offline => "offline",
                Update::SignIn => "signIn",
            };
            let _ = notify.call1(&JsValue::NULL, &name.into());
        })
    }

    pub fn list(&self, agent: &str) -> String {
        serde_json::to_string(
            &self
                .items()
                .iter()
                .filter(|i| i.agent_id == agent)
                .collect::<Vec<_>>(),
        )
        .unwrap()
    }

    pub fn submit(
        &self,
        agent: &str,
        text: &str,
        mode: &str,
        attachments: &str,
    ) -> Result<(), String> {
        self.send(
            agent,
            text,
            mode,
            serde_json::from_str(attachments).map_err(|e| e.to_string())?,
        )
    }

    pub fn ack(&self, agent: &str, ids: Vec<String>) {
        self.acknowledge(agent, ids.into_iter())
    }

    pub fn flush(&self) {
        let ids: Vec<_> = self
            .items()
            .iter()
            .filter(|i| i.status == Status::Unconfirmed)
            .map(|i| i.id.clone())
            .collect();
        for id in ids {
            self.retry(&id);
        }
    }

    pub fn retry(&self, id: &str) {
        let mut items = self.items.borrow_mut();
        let Some(item) = items.iter_mut().find(|i| i.id == id && i.retryable()) else {
            return;
        };
        item.attempt += 1;
        item.status = Status::Sending;
        item.error.clear();
        let variables = item.variables();
        persist(&self.account, &HashSet::from([id]), &items);
        drop(items);
        (self.notify)(Update::Changed);

        // A logout or account change drops the scope. A websocket snapshot
        // may also have confirmed the same receipt before the HTTP response.
        let pending = Rc::downgrade(&self.items);
        let account = self.account.clone();
        let notify = self.notify.clone();
        let id = id.to_owned();
        spawn_local(async move {
            if pending.strong_count() == 0 {
                return;
            }
            let result = post_as(SUBMIT, variables, Some(&account)).await;
            let Some(queue) = pending.upgrade() else {
                return;
            };
            let mut items = queue.borrow_mut();
            let Some(item) = items.iter_mut().find(|i| i.id == id) else {
                return;
            };
            let (status, event) = match result {
                Ok(data) if item.confirmed(&data["submitInput"]) => {
                    (Status::Accepted, Update::Accepted)
                }
                Err(Failure::Interrupted) => (Status::Unconfirmed, Update::Offline),
                Err(Failure::Session) => (Status::Unconfirmed, Update::SignIn),
                other => {
                    item.error = match other {
                        Err(Failure::Rejected(message)) => message,
                        _ => "Server did not confirm the message receipt".into(),
                    };
                    (Status::Failed, Update::Changed)
                }
            };
            item.status = status;
            let attempt = item.attempt;
            persist(&account, &HashSet::from([&*id]), &items);
            drop(items);
            notify(event);
            // The socket may remain healthy through an HTTP proxy outage.
            // A manual retry, reconnect or acknowledgement supersedes this timer.
            if matches!(event, Update::Offline)
                && let Some(seconds) = receipt::RETRY_SECONDS.get(attempt - 1)
            {
                let retry = Closure::once_into_js(move || {
                    let Some(items) = pending.upgrade() else {
                        return;
                    };
                    let due = items.borrow().iter().any(|i| {
                        i.id == id && i.status == Status::Unconfirmed && i.attempt == attempt
                    });
                    if due {
                        Outbox {
                            account,
                            items,
                            notify,
                        }
                        .retry(&id);
                    }
                });
                let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(
                    retry.unchecked_ref(),
                    (*seconds * 1000) as i32,
                );
            }
        });
    }
}
