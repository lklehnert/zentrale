use super::*;
use crate::{
    browser::{post, window},
    conversation::Conversation,
};
use serde::Deserialize;
use serde_json::json;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlTextAreaElement, KeyboardEvent, js_sys::Function};

const PROMPTS: &str = "query($id:String!,$beforeId:String!){
    messages:recentMessages(agentId:$id,beforeId:$beforeId,promptsOnly:true){id content}}";

#[derive(Deserialize)]
struct Prompt {
    id: String,
    content: String,
}

#[wasm_bindgen]
#[derive(Default)]
pub struct Composer {
    account: String,
    owner: String,
    history: RefCell<Option<Rc<RefCell<History>>>>,
}

impl Composer {
    pub fn select(&mut self, owner: &str) {
        self.reset();
        self.owner = owner.into();
    }

    pub fn clear_saved(&self, owner: &str, text: &str) {
        if let Some(key) = draft_key(&self.account, owner)
            && let Ok(Some(tab)) = window().session_storage()
            && tab.get_item(&key).ok().flatten().as_deref() == Some(text)
        {
            let _ = tab.remove_item(&key);
        }
    }

    pub fn recall(&self, event: KeyboardEvent, chat: &Conversation) {
        self.navigate(event, None, || {
            History::start(
                chat.messages
                    .iter()
                    .filter(|m| m.role == "user")
                    .map(|m| (m.id.as_str(), m.content.as_str())),
                chat.agent_inputs
                    .iter()
                    .rev()
                    .map(|i| (i.id.as_str(), i.text.as_str())),
                chat.more && valid_id(&self.owner),
            )
        });
    }

    fn navigate(
        &self,
        event: KeyboardEvent,
        change: Option<Function>,
        start: impl FnOnce() -> History,
    ) {
        if event.default_prevented()
            || event.is_composing()
            || event.shift_key()
            || event.alt_key()
            || event.ctrl_key()
            || event.meta_key()
            || !matches!(event.key().as_str(), "ArrowUp" | "ArrowDown")
        {
            return;
        }
        let Some(field) = event
            .target()
            .and_then(|v| v.dyn_into::<HtmlTextAreaElement>().ok())
        else {
            return;
        };
        let Ok(Some(caret)) = field.selection_start() else {
            return;
        };
        if field.disabled() || field.read_only() || field.selection_end() != Ok(Some(caret)) {
            return;
        }
        let value = field.value();
        let previous = self.history.borrow().clone();
        let older = event.key() == "ArrowUp";
        if (!older && previous.is_none())
            || (!value.is_empty()
                && (previous
                    .as_ref()
                    .is_none_or(|h| h.borrow().current() != value)
                    || (caret != 0 && caret != field.text_length())))
        {
            return;
        }
        let active = previous.unwrap_or_else(|| Rc::new(RefCell::new(start())));
        let mut history = active.borrow_mut();
        let Some(next) = (if older {
            history.position.checked_add(1)
        } else {
            history.position.checked_sub(1)
        }) else {
            return;
        };
        if next > history.entries.len() && history.before.is_none() {
            return;
        }
        event.prevent_default();
        let account = self.account.clone();
        let owner = self.owner.clone();
        let target = field.clone();
        let apply = move |text: &str| {
            save(&account, &owner, text);
            if let Some(change) = change {
                let _ = change.call1(&JsValue::NULL, &text.into());
            } else {
                field.set_value(text);
            }
            let end = field.text_length();
            let _ = field.set_selection_range(end, end);
        };
        *self.history.borrow_mut() = (next > 0).then(|| active.clone());
        if next <= history.entries.len() {
            history.position = next;
            let text = history.current().to_owned();
            drop(history);
            apply(&text);
        } else if !history.loading {
            history.loading = true;
            drop(history);
            // An edit, a change of conversation or destruction of the view
            // drops the only strong reference while the request is in flight.
            let cursor = Rc::downgrade(&active);
            let owner = self.owner.clone();
            spawn_local(async move {
                while let Some(before) = cursor.upgrade().and_then(|h| h.borrow().before.clone()) {
                    let result = post(PROMPTS, json!({"id":owner,"beforeId":before})).await;
                    let Some(active) = cursor.upgrade() else {
                        return;
                    };
                    let mut history = active.borrow_mut();
                    history.loading = false;
                    if history.position + 1 != next
                        || !target.matches(":focus").unwrap_or(false)
                        || target.value() != value
                        || target.selection_start() != Ok(Some(caret))
                        || target.selection_end() != Ok(Some(caret))
                        || target.read_only()
                        || target.disabled()
                    {
                        return;
                    }
                    let Some(page) = result.ok().and_then(|mut data| {
                        serde_json::from_value::<Vec<Prompt>>(data["messages"].take()).ok()
                    }) else {
                        return;
                    };
                    history.before = page
                        .last()
                        .filter(|p| page.len() == 100 && p.id != before)
                        .map(|p| p.id.clone());
                    for p in page {
                        history.push(&p.content)
                    }
                    if next <= history.entries.len() {
                        history.position = next;
                        let text = history.current().to_owned();
                        drop(history);
                        apply(&text);
                        return;
                    }
                    history.loading = history.before.is_some();
                }
            });
        }
    }
}

fn save(account: &str, owner: &str, text: &str) {
    if let Some(key) = draft_key(account, owner)
        && let Ok(Some(tab)) = window().session_storage()
    {
        let _ = if text.is_empty() || side_question(text).is_some() {
            tab.remove_item(&key)
        } else {
            tab.set_item(&key, text)
        };
    }
}

#[wasm_bindgen]
impl Composer {
    #[wasm_bindgen(constructor)]
    pub fn new(account: String, owner: String) -> Self {
        Self {
            account,
            owner,
            ..Default::default()
        }
    }

    pub fn read(&self) -> Option<String> {
        let key = draft_key(&self.account, &self.owner)?;
        window().session_storage().ok()??.get_item(&key).ok()?
    }

    pub fn reset(&self) {
        self.history.take();
    }

    pub fn edit(&self, text: &str) {
        self.reset();
        save(&self.account, &self.owner, text);
    }

    pub fn key(&self, event: KeyboardEvent, snapshot: Function, change: Function) {
        self.navigate(event, Some(change), || {
            type Pairs = Vec<(String, String)>;
            let Some(data) = snapshot
                .call0(&JsValue::NULL)
                .ok()
                .and_then(|v| v.as_string())
            else {
                return History::default();
            };
            let Ok((saved, pending, more)) = serde_json::from_str::<(Pairs, Pairs, bool)>(&data)
            else {
                return History::default();
            };
            History::start(
                saved.iter().rev().map(|p| (p.0.as_str(), p.1.as_str())),
                pending.iter().rev().map(|p| (p.0.as_str(), p.1.as_str())),
                more && valid_id(&self.owner),
            )
        })
    }
}
