//! Adapter for the classic presentation. The socket, file bytes, timer and
//! conversation are owned by the same PrivateChat as in the GPUI workspace.
use super::*;
use std::cell::RefCell;
use web_sys::{File, js_sys::Function};

#[wasm_bindgen]
pub struct Ephemeral {
    inner: Rc<RefCell<PrivateChat>>,
    draft: Rc<RefCell<String>>,
    notify: Function,
}

fn entry(p: &PrivateChat, m: &Message) -> Value {
    let mut row = json!({"id":m.id,"type":m.role,"text":m.content,"streaming":m.streaming});
    if let Some(d) = &m.delivery {
        row["status"] = d.status.into();
        if let Some((name, size)) = &d.file {
            row["file"] = json!({"name":name,"size":size})
        }
    }
    if let Some(activity) = m.activities.first() {
        row["activity"] = activity.clone()
    }
    if let Some(file) = m.attachments.first() {
        let data = &p.session.files[&file.id];
        row["file"] = json!({"name":file.name,"size":data.trim_end_matches('=').len()*3/4})
    }
    row
}

fn publish(p: &PrivateChat, notify: &Function, sent: bool, problem: &str) {
    let s = &p.session;
    let mut view = json!({"model":s.model,"search":s.search,"vm":s.vm,"busy":s.busy,"stopping":s.stopping,
        "reading":p.reader.is_some(),"retrying":s.chat.agent_run_state.is_some(),"sent":sent,"error":problem});
    let messages = &s.chat.messages;
    if let Some(i) = s.changed {
        view["index"] = (messages.len() - 1 - i).into();
        view["item"] = entry(p, &messages[i]);
    } else {
        view["messages"] = Value::Array(messages.iter().rev().map(|m| entry(p, m)).collect());
    }
    let _ = notify.call1(&JsValue::NULL, &view.to_string().into());
}

#[wasm_bindgen]
impl Ephemeral {
    pub fn open(path: &str, notify: Function) -> Result<Ephemeral, JsValue> {
        let draft = Rc::new(RefCell::new(String::new()));
        let pending = draft.clone();
        let send = notify.clone();
        let holder = std::cell::OnceCell::new();
        let holder = Rc::new(holder);
        let source = holder.clone();
        let callback = Rc::new(move |action: Action| {
            let Some(inner): Option<Rc<RefCell<PrivateChat>>> =
                source.get().and_then(std::rc::Weak::upgrade)
            else {
                return;
            };
            let mut p = inner.borrow_mut();
            let result = match action {
                Action::Closed(reason) => {
                    let error = if !p.session.model.is_empty() {
                        ""
                    } else {
                        match reason.as_str() {
                            "vpn" => "Private Chats benötigen eine aktive VPN-Verbindung.",
                            "unconfigured" => {
                                "Für private Chats muss die Administration zuerst ein Standardmodell auswählen."
                            }
                            _ => "Der private Chat ist derzeit nicht verfügbar.",
                        }
                    };
                    let _ = send.call2(&JsValue::NULL, &JsValue::NULL, &error.into());
                    return;
                }
                Action::Discard => {
                    let _ = send.call1(&JsValue::NULL, &JsValue::NULL);
                    return;
                }
                Action::Frame(raw) => {
                    let Ok(frame) = serde_json::from_str::<Update>(&raw) else {
                        let _ = send.call1(&JsValue::NULL, &JsValue::NULL);
                        return;
                    };
                    p.session
                        .receive(frame)
                        .map(|_| false)
                        .map_err(String::from)
                }
                Action::Read => p.submit(pending.take(), true),
                Action::Send(_) => return,
            };
            match result {
                Ok(sent) => publish(&p, &send, sent, ""),
                Err(error) => publish(&p, &send, false, &error),
            }
        });
        let inner = Rc::new(RefCell::new(PrivateChat::connect(
            receipt_id()?,
            path,
            callback,
        )?));
        let _ = holder.set(Rc::downgrade(&inner));
        Ok(Ephemeral {
            inner,
            draft,
            notify,
        })
    }
    pub fn submit(&self, text: String, file: Option<File>) -> Result<(), JsValue> {
        let mut p = self.inner.borrow_mut();
        if p.locked() {
            return Ok(());
        }
        p.uploads = file.map(Upload::new).transpose()?.into_iter().collect();
        let sent = p.submit(text.clone(), false)?;
        if p.reader.is_some() {
            self.draft.replace(text);
        }
        publish(&p, &self.notify, sent, "");
        Ok(())
    }
    pub fn cancel(&self) {
        let mut p = self.inner.borrow_mut();
        self.draft.take();
        p.stop();
        publish(&p, &self.notify, false, "");
    }
    pub fn save(&self, key: &str, name: &str) {
        self.inner.borrow().save(key, name)
    }
}
