//! Browser I/O for the GPUI workspace. All state belongs to this page.
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    HtmlAnchorElement, HtmlTextAreaElement, KeyboardEvent, MessageEvent, Request, RequestInit,
    Response, WebSocket, Window,
};

pub enum Event {
    Route,
    Connected,
    Disconnected,
    Reconnect,
    Message(String),
    Submit(bool),
    Finished(Result<Value, String>),
}

type Notify = Rc<dyn Fn(Event)>;

fn window() -> Window {
    web_sys::window().expect("browser window")
}

fn input() -> HtmlTextAreaElement {
    window()
        .document()
        .unwrap()
        .get_element_by_id("draft")
        .unwrap()
        .unchecked_into()
}

pub fn navigate(path: &str) {
    let _ = window().location().assign(path);
}

pub fn download(agent: &str, file: &str) {
    if !crate::conversation::valid_id(agent) || !crate::conversation::valid_id(file) {
        return;
    }
    let link: HtmlAnchorElement = window()
        .document()
        .unwrap()
        .create_element("a")
        .unwrap()
        .unchecked_into();
    link.set_href(&format!("/attachments/{agent}/{file}?download=1"));
    link.set_download("");
    link.click();
}

async fn post(query: &str, variables: Value) -> Result<Value, String> {
    let options = RequestInit::new();
    options.set_method("POST");
    options.set_body(&JsValue::from_str(
        &json!({"query":query,"variables":variables}).to_string(),
    ));
    let request =
        Request::new_with_str_and_init("/graphql", &options).map_err(|_| "Ungültige Anfrage")?;
    request
        .headers()
        .set("Content-Type", "application/json")
        .map_err(|_| "Ungültige Anfrage")?;
    let response: Response = JsFuture::from(window().fetch_with_request(&request))
        .await
        .map_err(|_| "Verbindung unterbrochen")?
        .unchecked_into();
    if response.status() == 401 {
        let _ = window().location().replace("/");
        return Err("Anmeldung erforderlich".into());
    }
    let text = JsFuture::from(response.text().map_err(|_| "Keine Antwort")?)
        .await
        .map_err(|_| "Unvollständige Antwort")?;
    let mut result: Value = serde_json::from_str(&text.as_string().unwrap_or_default())
        .map_err(|_| format!("HTTP {}", response.status()))?;
    if let Some(message) = result["errors"][0]["message"].as_str() {
        return Err(message.into());
    }
    if !response.ok() || result["data"].is_null() {
        return Err(format!("HTTP {}", response.status()));
    }
    Ok(result["data"].take())
}

#[derive(Default)]
pub struct Browser {
    notify: Option<Notify>,
    socket: Option<WebSocket>,
    backoff: i32,
    active: String,
    drafts: HashMap<String, String>,
}

impl Browser {
    pub fn connect(&mut self, notify: Notify) {
        self.notify = Some(notify.clone());
        let hash = notify.clone();
        let change = Closure::<dyn Fn()>::new(move || hash(Event::Route));
        window().set_onhashchange(Some(change.into_js_value().unchecked_ref()));
        let keys = notify.clone();
        let key = Closure::<dyn Fn(KeyboardEvent)>::new(move |e: KeyboardEvent| {
            if e.key() == "Enter" && !e.shift_key() && !e.is_composing() {
                e.prevent_default();
                keys(Event::Submit(e.ctrl_key() || e.meta_key()));
            }
        });
        input().set_onkeydown(Some(key.into_js_value().unchecked_ref()));
        spawn_local(async move {
            if let Some(startup) = window().document().unwrap().get_element_by_id("startup") {
                startup.remove();
            }
            notify(Event::Route);
            notify(Event::Reconnect);
        });
    }

    pub fn open(&mut self) -> Result<(), String> {
        let socket =
            WebSocket::new("/events?after=latest").map_err(|_| "Verbindung nicht möglich")?;
        let opened = self.notify.clone().unwrap();
        let message = opened.clone();
        let closed = opened.clone();
        let on_open = Closure::<dyn Fn()>::new(move || opened(Event::Connected));
        let on_close = Closure::<dyn Fn()>::new(move || closed(Event::Disconnected));
        let on_message = Closure::<dyn Fn(MessageEvent)>::new(move |e: MessageEvent| {
            if let Some(data) = e.data().as_string() {
                message(Event::Message(data));
            }
        });
        socket.set_onopen(Some(on_open.into_js_value().unchecked_ref()));
        socket.set_onclose(Some(on_close.into_js_value().unchecked_ref()));
        socket.set_onmessage(Some(on_message.into_js_value().unchecked_ref()));
        self.socket = Some(socket);
        Ok(())
    }

    pub fn connected(&mut self) {
        self.backoff = 1000;
    }

    pub fn reconnect(&mut self) {
        self.socket = None;
        let delay = self.backoff.max(1000);
        self.backoff = (delay * 2).min(30000);
        let notify = self.notify.clone().unwrap();
        spawn_local(async move {
            if let Ok(status) = post("{status{authenticated}}", json!({})).await
                && status["status"]["authenticated"] == false
            {
                let _ = window().location().replace("/");
                return;
            }
            let retry = Closure::once_into_js(move || notify(Event::Reconnect));
            let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(
                retry.unchecked_ref(),
                delay,
            );
        });
    }

    pub fn send(&self, message: Value) {
        if let Some(socket) = &self.socket
            && socket.ready_state() == WebSocket::OPEN
            && socket.send_with_str(&message.to_string()).is_err()
        {
            let _ = socket.close();
        }
    }

    pub fn mutate(&self, query: &'static str, variables: Value) {
        let notify = self.notify.clone().unwrap();
        spawn_local(async move {
            notify(Event::Finished(post(query, variables).await));
        });
    }

    pub fn editor(&mut self, owner: &str, left: f32, right: f32) {
        let input = input();
        if self.active != owner {
            if !self.active.is_empty() {
                let text = input.value();
                if text.is_empty() {
                    self.drafts.remove(&self.active);
                } else {
                    self.drafts.insert(self.active.clone(), text);
                }
            }
            input.set_value(&self.drafts.remove(owner).unwrap_or_default());
            input.set_placeholder(if owner.starts_with("answer/") {
                "Eigene Antwort …"
            } else {
                "Nachricht schreiben …"
            });
            self.active = owner.into();
        }
        input.set_hidden(owner.is_empty());
        let style = input.style();
        let _ = style.set_property("left", &format!("{left}px"));
        let _ = style.set_property("width", &format!("calc(100% - {}px)", left + right));
    }

    pub fn draft(&self) -> (&str, String) {
        (&self.active, input().value())
    }

    pub fn clear(&mut self, owner: &str, text: &str) {
        if self.active == owner && input().value() == text {
            input().set_value("");
        }
        if self.drafts.get(owner).is_some_and(|s| s == text) {
            self.drafts.remove(owner);
        }
    }
}

pub fn location() -> String {
    window().location().hash().unwrap_or_default()
}

pub fn receipt_id() -> Result<String, String> {
    let mut id = [0; 16];
    window()
        .crypto()
        .and_then(|c| c.get_random_values_with_u8_array(&mut id))
        .map_err(|_| "Keine sichere Nachrichten-ID verfügbar")?;
    Ok(format!("{:032x}", u128::from_be_bytes(id)))
}
