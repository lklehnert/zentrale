//! Browser I/O for the GPUI workspace. All state belongs to this page.
use crate::composer::{Composer, slash_prefix};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    File, HtmlAnchorElement, HtmlButtonElement, HtmlInputElement, HtmlTextAreaElement,
    KeyboardEvent, MessageEvent, Request, RequestInit, RequestRedirect, Response, UrlSearchParams,
    WebSocket, Window,
};

pub enum Event {
    RetryTick,
    Side,
    SideInput(bool),
    SideSource(String, String),
    Route,
    Connected,
    Disconnected,
    Reconnect,
    Message(String),
    DraftArrow(KeyboardEvent),
    DraftChanged,
    Submit(bool),
    Command(String),
    CancelCommand,
    Palette,
    HomeModel(Value),
    HomeTarget(Option<String>),
    QuickAction(String),
    PrivateDefault(String, Value),
    Private(String, crate::workspace::private_chat::Action),
    Selected(String, Vec<File>),
    LoadOlder(u64),
    Page(u64, String, Result<Value, String>),
    SettingsLoaded(u64, &'static str, Result<Value, String>),
    SettingsFormClosed,
    Finished(Result<Value, String>),
    Uploaded(Result<Vec<Value>, String>),
    Delivery(crate::outbox::Update),
}

pub type Notify = Rc<dyn Fn(Event)>;

pub fn window() -> Window {
    web_sys::window().expect("browser window")
}

pub fn local_path(path: &str) -> String {
    let base = web_sys::js_sys::Reflect::get(&window(), &"__ZENTRALE_PREVIEW_BASE__".into())
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default();
    let prefix = if base.starts_with('/')
        && !base.starts_with("//")
        && !base.contains(['\\', '?', '#'])
        && !base.chars().any(char::is_control)
    {
        base.trim_end_matches('/')
    } else {
        ""
    };
    format!("{prefix}{path}")
}

fn input() -> HtmlTextAreaElement {
    window()
        .document()
        .unwrap()
        .get_element_by_id("draft")
        .unwrap()
        .unchecked_into()
}

fn attachment_button() -> HtmlButtonElement {
    window()
        .document()
        .unwrap()
        .get_element_by_id("attach-files")
        .unwrap()
        .unchecked_into()
}

pub use crate::appearance::label;

pub fn navigate(path: &str) {
    let _ = window().location().assign(path);
}

pub fn download(agent: &str, file: &str) {
    if !crate::conversation::valid_id(agent) || !crate::conversation::valid_id(file) {
        return;
    }
    download_path(&format!("/attachments/{agent}/{file}?download=1"));
}

pub fn download_path(path: &str) {
    let link: HtmlAnchorElement = window()
        .document()
        .unwrap()
        .create_element("a")
        .unwrap()
        .unchecked_into();
    link.set_href(path);
    link.set_download("");
    link.click();
}

async fn upload_as(path: &str, file: &File, account: Option<&str>) -> Result<Value, String> {
    let query = UrlSearchParams::new().map_err(|_| label("Ungültiger Dateiname"))?;
    query.set("name", &file.name());
    let url = format!("{path}?{}", query.to_string());
    request(&url, "application/octet-stream", file, account)
        .await
        .map_err(problem)
}

pub enum Failure {
    Interrupted,
    Session,
    Rejected(String),
}

fn problem(error: Failure) -> String {
    match error {
        Failure::Session => {
            let _ = window().location().reload();
            "Anmeldung erforderlich".into()
        }
        Failure::Interrupted => label("Verbindung unterbrochen").into(),
        Failure::Rejected(message) => message,
    }
}

pub(super) async fn request_json(
    path: &str,
    content_type: &str,
    body: &JsValue,
) -> Result<Value, String> {
    request(path, content_type, body, None)
        .await
        .map_err(problem)
}

async fn request(
    path: &str,
    content_type: &str,
    body: &JsValue,
    account: Option<&str>,
) -> Result<Value, Failure> {
    use Failure::*;
    let options = RequestInit::new();
    if body.is_undefined() {
        options.set_method("GET")
    } else {
        options.set_method("POST");
        options.set_body(body);
    }
    if account.is_some() && path == "/api" {
        options.set_signal(Some(&web_sys::AbortSignal::timeout_with_u32(15_000)));
        if body.as_string().is_some_and(|s| s.len() < 60_000) {
            let _ = web_sys::js_sys::Reflect::set(&options, &"keepalive".into(), &JsValue::TRUE);
        }
    }
    options.set_redirect(RequestRedirect::Error);
    let invalid = |_| Rejected(label("Ungültige Anfrage").into());
    let request = Request::new_with_str_and_init(path, &options).map_err(invalid)?;
    request
        .headers()
        .set("Content-Type", content_type)
        .map_err(invalid)?;
    if let Some(id) = account.filter(|s| !s.is_empty()) {
        request
            .headers()
            .set("X-Zentrale-Account", id)
            .map_err(invalid)?;
    }
    let response: Response = JsFuture::from(window().fetch_with_request(&request))
        .await
        .map_err(|_| Interrupted)?
        .unchecked_into();
    let status = response.status();
    if status == 401 {
        return Err(Session);
    }
    if path == "/api" && (status >= 500 || matches!(status, 404 | 408 | 429)) {
        return Err(Interrupted);
    }
    let text = JsFuture::from(response.text().map_err(|_| Interrupted)?)
        .await
        .map_err(|_| Interrupted)?;
    let result: Value =
        serde_json::from_str(&text.as_string().unwrap_or_default()).map_err(|_| {
            if response.ok() {
                Interrupted
            } else {
                Rejected(format!("HTTP {status}"))
            }
        })?;
    if !response.ok() {
        return Err(Rejected(
            result["message"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("HTTP {status}")),
        ));
    }
    Ok(result)
}

pub async fn post(query: &str, variables: Value) -> Result<Value, String> {
    post_as(query, variables, None).await.map_err(problem)
}

pub async fn post_as(
    query: &str,
    variables: Value,
    account: Option<&str>,
) -> Result<Value, Failure> {
    let body = json!({"query":query,"variables":variables});
    request(
        "/api",
        "application/json",
        &JsValue::from_str(&body.to_string()),
        account,
    )
    .await
}

// Files stay as browser-backed blobs. Only their immutable receipt IDs enter
// the message. Keep successful uploads across a lost mutation acknowledgement.
#[derive(Clone)]
pub struct Upload {
    pub id: String,
    pub file: File,
    acknowledged: Rc<std::cell::OnceCell<Value>>,
}

impl Upload {
    pub fn new(file: File) -> Result<Self, String> {
        Ok(Self {
            id: receipt_id()?,
            file,
            acknowledged: Default::default(),
        })
    }

    async fn persist(&self, agent: &str, account: &str) -> Result<Value, String> {
        if let Some(metadata) = self.acknowledged.get() {
            return Ok(metadata.clone());
        }
        if !crate::conversation::valid_id(agent) {
            return Err("Ungültige Unterhaltung".into());
        }
        let metadata = upload_as(
            &format!("/attachments/{agent}/{}", self.id),
            &self.file,
            Some(account),
        )
        .await?;
        if metadata["id"] != self.id
            || metadata["agentId"] != agent
            || metadata["name"] != self.file.name()
            || metadata["size"].as_u64() != Some(self.file.size() as u64)
        {
            return Err("Ungültige Upload-Bestätigung".into());
        }
        let _ = self.acknowledged.set(metadata.clone());
        Ok(metadata)
    }
}

#[derive(Default)]
pub struct Browser {
    pub notify: Option<Notify>,
    socket: Option<WebSocket>,
    backoff: i32,
    active: String,
    pub composer: Rc<RefCell<Composer>>,
    drafts: HashMap<String, String>,
    slash_active: Rc<Cell<bool>>,
    has_text: Rc<Cell<bool>>,
}

impl Browser {
    pub fn connect(&mut self, account: &str, notify: Notify) {
        self.composer
            .replace(Composer::new(account.into(), String::new()));
        self.notify = Some(notify.clone());
        let hash = notify.clone();
        let change = Closure::<dyn Fn()>::new(move || hash(Event::Route));
        window().set_onhashchange(Some(change.into_js_value().unchecked_ref()));
        let settings = notify.clone();
        let refresh = Closure::<dyn Fn()>::new(move || settings(Event::SettingsFormClosed));
        let _ = crate::forms::panel()
            .add_event_listener_with_callback("close", refresh.into_js_value().unchecked_ref());
        let palette = notify.clone();
        let shortcut = Closure::<dyn Fn(KeyboardEvent)>::new(move |e: KeyboardEvent| {
            if (e.ctrl_key() || e.meta_key())
                && !e.shift_key()
                && !e.alt_key()
                && !e.is_composing()
                && e.key().eq_ignore_ascii_case("k")
            {
                e.prevent_default();
                if e.repeat() {
                    return;
                }
                let doc = window().document().unwrap();
                if doc
                    .document_element()
                    .is_some_and(|root| root.has_attribute("data-kit-palette"))
                {
                    crate::workspace::palette::dismiss()
                } else if doc
                    .query_selector("dialog[open],#panel[data-loading],#panel:not([hidden],[data-settings]),html[data-kit-dialog]")
                    .ok()
                    .flatten()
                    .is_none()
                {
                    palette(Event::Palette)
                }
            }
        });
        let _ = window()
            .add_event_listener_with_callback("keydown", shortcut.into_js_value().unchecked_ref());
        let keys = notify.clone();
        let key = Closure::<dyn Fn(KeyboardEvent)>::new(move |e: KeyboardEvent| {
            if e.is_composing() || input().read_only() {
                return;
            }
            if e.key() == "Enter" && !e.shift_key() {
                e.prevent_default();
                keys(Event::Submit(e.ctrl_key() || e.meta_key()));
            } else if e.key() == "Escape" && slash_prefix(&input().value()).is_some() {
                e.prevent_default();
                keys(Event::CancelCommand);
            } else if matches!(e.key().as_str(), "ArrowUp" | "ArrowDown") {
                keys(Event::DraftArrow(e));
            }
        });
        input().set_onkeydown(Some(key.into_js_value().unchecked_ref()));
        let sender = notify.clone();
        let selecting = self.slash_active.clone();
        let has_text = self.has_text.clone();
        let composer = self.composer.clone();
        let change = Closure::<dyn Fn()>::new(move || {
            let value = input().value();
            composer.borrow().edit(&value);
            let prefix = slash_prefix(&value);
            let nonempty = !value.trim().is_empty();
            has_text.set(nonempty);
            if selecting.replace(prefix.is_some()) || prefix.is_some() {
                sender(Event::Command(if prefix.is_some() {
                    value
                } else {
                    String::new()
                }));
            } else {
                sender(Event::DraftChanged);
            }
        });
        input().set_oninput(Some(change.into_js_value().unchecked_ref()));
        let focus = Closure::<dyn Fn()>::new({
            let notify = notify.clone();
            move || {
                let notify = notify.clone();
                spawn_local(async move { notify(Event::DraftChanged) });
            }
        })
        .into_js_value();
        let document = window().document().unwrap();
        for id in ["draft", "side-draft"] {
            let field = document.get_element_by_id(id).unwrap();
            for event in ["focus", "blur"] {
                let _ = field.add_event_listener_with_callback(event, focus.unchecked_ref());
            }
        }
        spawn_local(async move {
            if let Some(startup) = window().document().unwrap().get_element_by_id("startup") {
                startup.remove();
            }
            notify(Event::Route);
            notify(Event::Reconnect);
        });
    }

    pub fn open(&mut self) -> Result<(), String> {
        let socket = WebSocket::new("/events?after=latest")
            .map_err(|_| label("Verbindung nicht möglich"))?;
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
        if let Some(socket) = self.socket.clone() {
            crate::watch::connect(move |frame| {
                if socket.ready_state() == WebSocket::OPEN
                    && socket.send_with_str(&frame.to_string()).is_err()
                {
                    let _ = socket.close();
                }
            });
        }
    }

    pub fn reconnect(&mut self, account: Value) {
        self.socket = None;
        let delay = self.backoff.max(1000);
        self.backoff = (delay * 2).min(30000);
        let notify = self.notify.clone().unwrap();
        spawn_local(async move {
            if let Ok(status) = post("status", json!({})).await
                && (status["status"]["authenticated"] == false
                    || status["status"]["user"]["id"] != account)
            {
                let _ = window().location().reload();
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

    pub fn show_attachment(&self, visible: bool) {
        let button = attachment_button();
        button.set_hidden(!visible);
        if visible {
            let label = label("Dateien anhängen");
            let _ = button.set_attribute("aria-label", label);
            button.set_title(label);
        }
    }

    pub fn hide_editor(&self) {
        input().set_hidden(true);
        self.show_attachment(false);
    }

    fn pick_files(owner: String, notify: Notify) {
        let picker = || {
            window()
                .document()
                .unwrap()
                .get_element_by_id("files")
                .unwrap()
                .unchecked_into::<HtmlInputElement>()
        };
        let input = picker();
        input.set_multiple(!owner.starts_with("private/"));
        let changed = Closure::<dyn Fn()>::new(move || {
            let input = picker();
            if let Some(list) = input.files() {
                let selected = (0..list.length()).filter_map(|i| list.get(i)).collect();
                input.set_value("");
                notify(Event::Selected(owner.clone(), selected));
            }
        });
        input.set_onchange(Some(changed.into_js_value().unchecked_ref()));
        input.click();
    }

    pub fn older(&self, generation: u64, agent: &str, before: &str) {
        let notify = self.notify.clone().unwrap();
        let args = json!({"id":agent, "before":before});
        let before = before.to_owned();
        spawn_local(async move {
            let page = post(crate::workspace::OLDER, args).await;
            notify(Event::Page(generation, before, page));
        });
    }

    pub fn mutate(&self, query: &'static str, variables: Value) {
        let notify = self.notify.clone().unwrap();
        spawn_local(async move { notify(Event::Finished(post(query, variables).await)) });
    }

    pub fn prepare(&self, agent: String, account: String, files: Vec<Upload>) {
        let notify = self.notify.clone().unwrap();
        spawn_local(async move {
            let mut uploads = Vec::new();
            for file in files {
                match file.persist(&agent, &account).await {
                    Ok(metadata) => uploads.push(metadata),
                    Err(e) => {
                        notify(Event::Uploaded(Err(format!("{}, {e}", file.file.name()))));
                        return;
                    }
                }
            }
            notify(Event::Uploaded(Ok(uploads)));
        });
    }

    pub fn editor(&mut self, owner: &str, visible: bool, locked: bool) -> bool {
        let input = input();
        let changed = self.active != owner;
        if changed {
            let button = attachment_button();
            button.set_onclick(None);
            if let Some(notify) = self.notify.clone().filter(|_| !owner.is_empty()) {
                let owner = owner.to_owned();
                let click = Closure::<dyn Fn()>::new(move || {
                    Self::pick_files(owner.clone(), notify.clone())
                });
                button.set_onclick(Some(click.into_js_value().unchecked_ref()));
            }
            if !self.active.is_empty() && !self.active.starts_with("private/") {
                let text = input.value();
                if text.is_empty() {
                    self.drafts.remove(&self.active);
                } else {
                    self.drafts.insert(self.active.clone(), text);
                }
            }
            self.composer.borrow_mut().select(owner);
            let draft = self
                .drafts
                .remove(owner)
                .or_else(|| self.composer.borrow().read())
                .unwrap_or_default();
            self.slash_active.set(slash_prefix(&draft).is_some());
            input.set_value(&draft);
            let private = owner.starts_with("private/");
            if crate::conversation::valid_id(owner) {
                let _ = input.set_attribute("data-conversation", owner);
            } else {
                let _ = input.remove_attribute("data-conversation");
            }
            for (key, enabled, disabled) in [
                ("autocomplete", "on", "off"),
                ("autocorrect", "on", "off"),
                ("spellcheck", "true", "false"),
            ] {
                let _ = input.set_attribute(key, if private { disabled } else { enabled });
            }
            self.active = owner.into();
        }
        input.set_hidden(!visible || owner.is_empty());
        input.set_read_only(locked);
        self.has_text.set(!input.value().trim().is_empty());
        changed
    }

    pub fn transcript(&self, messages: &[crate::conversation::Message], progress: Option<&str>) {
        let doc = window().document().unwrap();
        let list: web_sys::HtmlElement = doc
            .get_element_by_id("accessible-transcript")
            .unwrap()
            .unchecked_into();
        let mut next = list.first_element_child();
        for (message, duration) in crate::conversation::timed_messages(messages) {
            let author = match message.role.as_str() {
                "user" => label("Du"),
                "assistant" if !message.streaming && message.model_name.is_empty() => {
                    label("Antwort")
                }
                "assistant" if !message.streaming => {
                    zentrale_transcript::model_title(&message.model_name)
                }
                _ => continue,
            };
            if message.content.is_empty() {
                continue;
            }
            let entry = if let Some(entry) = next {
                next = entry.next_element_sibling();
                entry
            } else {
                let entry = doc.create_element("li").unwrap();
                list.append_child(&entry).unwrap();
                entry
            };
            let content = if message.role == "assistant" {
                crate::markdown::accessible_answer(&message.content)
            } else {
                std::borrow::Cow::Borrowed(message.content.as_str())
            };
            let text = match duration {
                Some(duration) => format!(
                    "{author}. {content} ({})",
                    crate::conversation::format_duration(duration)
                ),
                None => format!("{author}. {content}"),
            };
            if entry.text_content().as_deref() != Some(&text) {
                entry.set_text_content(Some(&text));
            }
        }
        while let Some(entry) = next {
            next = entry.next_element_sibling();
            entry.remove();
        }
        let _ = list.set_attribute("aria-label", label("Unterhaltungsverlauf"));
        list.set_hidden(list.first_element_child().is_none());
        let status = doc.get_element_by_id("response-status").unwrap();
        let progress = progress.unwrap_or_default();
        if status.text_content().as_deref() != Some(progress) {
            status.set_text_content(Some(progress));
        }
    }

    pub fn draft_placeholder(&self, steering: bool) {
        input().set_placeholder(if self.active.starts_with("answer/") {
            label("Eigene Antwort …")
        } else if steering {
            label("Anweisung schreiben …")
        } else {
            label("Nachricht schreiben …")
        });
    }

    pub fn draft(&self) -> (&str, String) {
        (&self.active, input().value())
    }

    pub fn has_text(&self) -> bool {
        self.has_text.get()
    }

    pub fn move_draft(&mut self, from: &str, to: &str, text: &str) {
        self.clear(from, text);
        if !text.is_empty() {
            self.drafts.insert(to.to_owned(), text.to_owned());
        }
    }

    pub fn clear(&mut self, owner: &str, text: &str) {
        self.composer.borrow().clear_saved(owner, text);
        if self.active == owner && input().value() == text {
            self.composer.borrow().reset();
            self.slash_active.set(false);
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
        .map_err(|_| label("Keine sichere Nachrichten-ID verfügbar"))?;
    Ok(format!("{:032x}", u128::from_be_bytes(id)))
}

// The callback never opens a chat, socket, or history entry.
#[wasm_bindgen::prelude::wasm_bindgen]
pub async fn complete_login(params: web_sys::UrlSearchParams) {
    let win = window();
    let doc = win.document().unwrap();
    let find = |selector: &str| doc.query_selector(selector).unwrap().unwrap();
    let lang = crate::appearance::current().locale();
    doc.document_element()
        .unwrap()
        .set_attribute("lang", lang)
        .unwrap();
    find("h1").set_text_content(Some(label("Browser-Anmeldung")));
    let unique = |key: &str, limit: usize| {
        params.get(key).filter(|s| {
            params.get_all(key).length() == 1 && !s.is_empty() && s.encode_utf16().count() <= limit
        })
    };
    let ok = match (unique("code", 4096), unique("state", 1024)) {
        (Some(code), Some(state))
            if !params.has("error")
                && win
                    .location()
                    .pathname()
                    .unwrap_or_default()
                    .ends_with("/oauth/callback") =>
        {
            post(
                "completeBrowserLogin",
                serde_json::json!({"state":state,"code":code}),
            )
            .await
            .is_ok_and(|data| data["completeBrowserLogin"] == true)
        }
        _ => false,
    };
    let message = find("p");
    message
        .set_attribute("role", if ok { "status" } else { "alert" })
        .unwrap();
    message.set_text_content(Some(if ok{
        label("Anmeldung übermittelt. Kehre zum ursprünglichen Fenster zurück.")
    } else {
        crate::appearance::variant("Diese Anmeldung konnte nicht abgeschlossen werden. Starte sie im ursprünglichen Fenster erneut.","Sign-in could not be completed. Start again in the original window.")
    }));
    let button = find("button").unchecked_into::<web_sys::HtmlButtonElement>();
    button.set_text_content(Some(label("Fenster schließen")));
    button.set_hidden(false);
    let close = wasm_bindgen::closure::Closure::<dyn Fn()>::new(move || {
        let _ = win.close();
    });
    button.set_onclick(Some(close.into_js_value().unchecked_ref()));
}
