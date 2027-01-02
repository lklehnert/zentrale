use super::*;
use crate::{
    browser::{Notify, window},
    private::{Session, Update},
};
use web_sys::{CloseEvent, FileReader, HtmlAnchorElement, MessageEvent, WebSocket, js_sys::Date};

pub enum Action {
    Frame(Result<Update, serde_json::Error>),
    Send(Value),
    Keys(u64, bool),
    Closed(String),
    Read,
    Discard,
}

const IDLE_MS: i32 = 30 * 60 * 1000;
const EVENTS: [&str; 5] = ["pointerdown", "wheel", "keydown", "touchmove", "input"];

pub(super) struct Draft {
    pub owner: String,
    pub network: Network,
    pub model: Value,
    pub target: Option<String>,
}

pub(super) struct PrivateChat {
    pub owner: String,
    pub network: Network,
    pub session: Session,
    pub uploads: Vec<Upload>,
    pub reader: Option<FileReader>,
    socket: WebSocket,
    notify: Rc<dyn Fn(Action)>,
    activity: Closure<dyn Fn()>,
    expire: Closure<dyn Fn()>,
    discard: Closure<dyn Fn()>,
    timer: Rc<std::cell::Cell<i32>>,
    keys_request: Option<u64>,
}

impl PrivateChat {
    fn open(sender: Notify, network: Network, target: &str, choice: Value) -> Result<Self, String> {
        let id = format!("private/{}", receipt_id()?);
        let owner = id.clone();
        let notify: Rc<dyn Fn(Action)> =
            Rc::new(move |action| sender(Event::Private(id.clone(), action)));
        Self::connect(owner, "/private-chat", notify, network, target, choice)
    }

    fn connect(
        owner: String,
        path: &str,
        notify: Rc<dyn Fn(Action)>,
        network: Network,
        target: &str,
        choice: Value,
    ) -> Result<Self, String> {
        let url = web_sys::Url::new_with_base(path, &window().location().origin().unwrap())
            .map_err(|_| tr("Ungültige Adresse"))?;
        if url.origin() != window().location().origin().unwrap()
            || !url.pathname().ends_with("/private-chat")
            || !url.search().is_empty()
            || !url.hash().is_empty()
        {
            return Err(tr("Ungültige Adresse").into());
        }
        let route = if network == Network::Tor {
            "tor"
        } else {
            "vpn"
        };
        let target = if target.is_empty() {
            String::new()
        } else {
            format!("&target={target}")
        };
        url.set_search(&format!("?network={route}{target}&choice=1"));
        url.set_protocol(if url.protocol() == "https:" {
            "wss:"
        } else {
            "ws:"
        });
        let socket =
            WebSocket::new(&url.href()).map_err(|_| tr("Privater Chat nicht verfügbar"))?;
        let open = Closure::<dyn Fn()>::new({
            let socket = socket.clone();
            move || {
                let frame = json!({"type":"model","choice":choice});
                if socket.send_with_str(&frame.to_string()).is_err() {
                    let _ = socket.close();
                }
            }
        });
        socket.set_onopen(Some(open.into_js_value().unchecked_ref()));
        let emit = notify.clone();
        let message = Closure::<dyn Fn(MessageEvent)>::new(move |e: MessageEvent| {
            if let Some(data) = e.data().as_string() {
                match serde_json::from_str(&data) {
                    Ok(Update::Terminal { id, frame }) => {
                        crate::terminal::private_frame(&id, &frame)
                    }
                    result => emit(Action::Frame(result)),
                }
            }
        });
        let emit = notify.clone();
        let closed = Closure::<dyn Fn(CloseEvent)>::new(move |e: CloseEvent| {
            emit(Action::Closed(e.reason()))
        });
        socket.set_onmessage(Some(message.into_js_value().unchecked_ref()));
        socket.set_onclose(Some(closed.into_js_value().unchecked_ref()));
        let emit = notify.clone();
        let discard = Closure::<dyn Fn()>::new(move || emit(Action::Discard));
        let _ =
            window().add_event_listener_with_callback("pagehide", discard.as_ref().unchecked_ref());
        let last = Rc::new(std::cell::Cell::new(Date::now()));
        let timer = Rc::new(std::cell::Cell::new(0));
        let emit = notify.clone();
        let expire = Closure::<dyn Fn()>::new({
            let last = last.clone();
            move || {
                if Date::now() - last.get() >= f64::from(IDLE_MS) {
                    emit(Action::Discard)
                }
            }
        });
        let callback = expire.as_ref().clone();
        let _ = window()
            .document()
            .unwrap()
            .add_event_listener_with_callback("visibilitychange", callback.unchecked_ref());
        let activity = Closure::<dyn Fn()>::new({
            let socket = socket.clone();
            let timer = timer.clone();
            let emit = notify.clone();
            let last_sent = std::cell::Cell::new(0.);
            move || {
                let now = Date::now();
                if now - last.get() >= f64::from(IDLE_MS) {
                    emit(Action::Discard);
                    return;
                }
                last.set(now);
                window().clear_timeout_with_handle(timer.get());
                if let Ok(handle) = window().set_timeout_with_callback_and_timeout_and_arguments_0(
                    callback.unchecked_ref(),
                    IDLE_MS + 1,
                ) {
                    timer.set(handle)
                }
                if now - last_sent.get() >= 1000. && socket.ready_state() == WebSocket::OPEN {
                    last_sent.set(now);
                    let _ = socket.send_with_str(r#"{"type":"activity"}"#);
                }
            }
        });
        for event in EVENTS {
            let _ =
                window().add_event_listener_with_callback(event, activity.as_ref().unchecked_ref());
        }
        let _ = activity
            .as_ref()
            .unchecked_ref::<web_sys::js_sys::Function>()
            .call0(&JsValue::NULL);
        Ok(Self {
            owner,
            network,
            socket,
            notify,
            activity,
            expire,
            discard,
            timer,
            session: Session::default(),
            reader: None,
            uploads: vec![],
            keys_request: None,
        })
    }

    pub fn terminal(&self) {
        if self.session.vm && !self.session.busy {
            crate::terminal::open_private(self.socket.clone());
        }
    }

    pub fn locked(&self) -> bool {
        self.session.model.is_empty() || self.session.stopping || self.reader.is_some()
    }

    pub(super) fn control(&self) -> Rc<dyn Fn(Value)> {
        let notify = self.notify.clone();
        // A slash command may be running inside a GPUI entity update.
        // Dispatch after it returns, with the original socket's owner ID.
        Rc::new(move |value| {
            let post = notify.clone();
            wasm_bindgen_futures::spawn_local(async move { post(Action::Send(value)) });
        })
    }

    pub(super) fn keys(&self) -> impl Fn(bool) + use<> {
        let notify = self.notify.clone();
        move |compatible| {
            let scope = forms::generation();
            let _ = forms::panel().set_attribute("data-loading", "");
            let send = notify.clone();
            wasm_bindgen_futures::spawn_local(async move { send(Action::Keys(scope, compatible)) });
        }
    }

    fn send(&self, value: Value) -> Result<(), &'static str> {
        if self.socket.ready_state() == WebSocket::OPEN
            && self.socket.send_with_str(&value.to_string()).is_ok()
        {
            return Ok(());
        }
        Err(tr("Der private Chat wurde getrennt."))
    }

    fn submit(&mut self, text: String, ready: bool) -> Result<bool, String> {
        if self.session.stopping
            || self.session.model.is_empty()
            || (text.trim().is_empty() && self.uploads.is_empty())
        {
            return Ok(false);
        }
        let id = receipt_id()?;
        let (name, size) = self.uploads.first().map_or_else(
            || (String::new(), -1),
            |u| (u.file.name(), u.file.size() as i64),
        );
        if (size >= 0 && !self.session.uploads)
            || !zentrale_engine::receipt::admit_private(&id, &text, &name, size, 0, 0)
        {
            return Err(tr("Maximal 64.000 Byte Text und 25 MiB pro Datei.").into());
        }
        let mut frame =
            json!({"id":id,"type":if self.session.busy{"steer"}else{"question"},"text":text});
        let mut name = None;
        if let Some(file) = self.uploads.first() {
            let failed = tr("Anhang konnte nicht gelesen werden.");
            if !ready {
                if self.reader.is_some() {
                    return Ok(false);
                }
                let reader = FileReader::new().map_err(|_| failed)?;
                let emit = self.notify.clone();
                let done = Closure::<dyn Fn()>::new(move || emit(Action::Read));
                reader.set_onloadend(Some(done.into_js_value().unchecked_ref()));
                reader.read_as_data_url(&file.file).map_err(|_| failed)?;
                self.reader = Some(reader);
                return Ok(false);
            }
            let Some(reader) = self.reader.take() else {
                return Ok(false);
            };
            let url = reader
                .result()
                .ok()
                .and_then(|v| v.as_string())
                .ok_or(failed)?;
            let (_, data) = url.split_once(',').ok_or(failed)?;
            name = Some((file.file.name(), file.file.size() as u64));
            frame["file"] = json!({"name":file.file.name(),"data":data});
        } else if ready {
            return Ok(false);
        }
        self.send(frame)?;
        self.uploads.clear();
        self.session.sent(&id, text, name);
        Ok(true)
    }

    fn stop(&mut self) {
        self.abort_read();
        if !self.session.stopping && self.send(json!({"type":"cancel"})).is_ok() {
            self.session.stopping = true;
        }
    }

    fn abort_read(&mut self) {
        if let Some(reader) = self.reader.take() {
            reader.set_onloadend(None);
            reader.abort();
        }
    }

    pub(super) fn save(&self, key: &str, name: &str) {
        let Some(data) = self.session.files.get(key) else {
            return;
        };
        let link: HtmlAnchorElement = window()
            .document()
            .unwrap()
            .create_element("a")
            .unwrap()
            .unchecked_into();
        link.set_download(name);
        link.set_href(&format!("data:application/octet-stream;base64,{data}"));
        link.click();
    }
}

impl Drop for PrivateChat {
    fn drop(&mut self) {
        self.abort_read();
        self.socket.set_onopen(None);
        self.socket.set_onmessage(None);
        self.socket.set_onclose(None);
        let _ = self.socket.close();
        window().clear_timeout_with_handle(self.timer.get());
        let _ = window()
            .remove_event_listener_with_callback("pagehide", self.discard.as_ref().unchecked_ref());
        let _ = window()
            .document()
            .unwrap()
            .remove_event_listener_with_callback(
                "visibilitychange",
                self.expire.as_ref().unchecked_ref(),
            );
        for event in EVENTS {
            let _ = window()
                .remove_event_listener_with_callback(event, self.activity.as_ref().unchecked_ref());
        }
    }
}

impl Workspace {
    pub(super) fn start_private(&mut self) {
        if self.pending.is_some() {
            return;
        }
        let network = if self.current_network() == Network::Tor {
            Network::Tor
        } else {
            Network::Vpn
        };
        if self.private.is_some() || self.private_draft.is_some() {
            self.end_private();
            self.discard_private_draft();
            return;
        }
        let owner = match receipt_id() {
            Ok(id) => format!("private/{id}"),
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        forms::abandon();
        self.close_side();
        self.menu = false;
        self.error = None;
        self.private_draft = Some(Draft {
            owner: owner.clone(),
            network,
            model: Value::Null,
            target: None,
        });
        let notify = self.web.notify.clone().unwrap();
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(mut data) = crate::browser::post("privateTargets", json!({})).await {
                let mut choice = data["choice"].take();
                if let Some(model) = forms::rows(&data, "choices")
                    .iter()
                    .find(|model| zentrale_engine::models::same(&choice, model))
                {
                    choice["providerKind"] = model["providerKind"].clone();
                }
                notify(Event::PrivateDefault(owner, choice));
            }
        });
    }

    pub(super) fn discard_private_draft(&mut self) {
        if let Some(draft) = self.private_draft.take() {
            self.uploads.remove(&draft.owner);
            self.web.editor("", false, false);
        }
    }

    pub(super) fn submit_private_draft(&mut self) {
        let Some(draft) = &self.private_draft else {
            return;
        };
        let (owner, text) = self.web.draft();
        if owner != draft.owner || (text.trim().is_empty() && !self.has_attachments(owner)) {
            return;
        }
        if self.start_model().is_empty() {
            forms::command(|| self.choose_home_model());
            return;
        }
        let mut choice = models::reference(&draft.model);
        if let Some(level) = draft.model["reasoningLevel"].as_str() {
            choice["reasoningLevel"] = json!(level);
        }
        match PrivateChat::open(
            self.web.notify.clone().unwrap(),
            draft.network,
            draft.target.as_deref().unwrap_or_default(),
            choice,
        ) {
            Ok(mut session) => {
                session.uploads = self.uploads.remove(owner).unwrap_or_default();
                let owner = owner.to_owned();
                self.web.move_draft(&owner, &session.owner, &text);
                self.web.editor(&session.owner, true, true);
                self.private_draft = None;
                self.private = Some(session);
                self.command.clear();
                self.menu = false;
                self.error = None;
                self.scroll = ScrollHandle::default();
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn end_private(&mut self) {
        if self.private.take().is_some() {
            crate::terminal::close();
            self.command.clear();
            forms::abandon();
            dialogs::dismiss();
            self.web.transcript(&[], None);
            self.web.editor("", false, false);
            self.error = None;
            self.menu = false;
            self.scroll = ScrollHandle::default();
            if self.route == Route::parse(&location()) {
                self.watch();
            }
        }
    }

    pub(super) fn retry_private(&mut self) {
        let Some(p) = self.private.as_mut() else {
            return;
        };
        let Some((id, _)) = &p.session.failed else {
            return;
        };
        if p.locked() || p.session.busy {
            return;
        }
        if let Err(message) = p.send(json!({"type":"retry","id":id})) {
            self.error = Some(message.into());
            return;
        }
        p.session.failed = None;
        p.session.busy = true;
        self.error = None;
        self.scroll.scroll_to_bottom();
    }

    pub(super) fn stop_private(&mut self) {
        if let Some(p) = &mut self.private {
            p.stop();
        }
    }

    pub(super) fn send_private(&mut self, ready: bool) {
        let Some(p) = &mut self.private else { return };
        let (owner, text) = self.web.draft();
        if owner != p.owner {
            return;
        }
        match p.submit(text.clone(), ready) {
            Ok(true) => {
                self.web.clear(&p.owner, &text);
                self.error = None;
                self.scroll.scroll_to_bottom()
            }
            Ok(false) => (),
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn private_event(
        &mut self,
        owner: String,
        action: Action,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let Some(p) = self.private.as_mut().filter(|p| p.owner == owner) else {
            return Ok(());
        };
        match action {
            Action::Send(value) => p.send(value)?,
            Action::Keys(scope, compatible) => {
                if scope == forms::generation() {
                    if let Err(message) = p.send(json!({"type":"ssh","compatible":compatible})) {
                        forms::abandon();
                        return Err(message.into());
                    }
                    p.keys_request = Some(scope);
                }
            }
            Action::Read => self.send_private(true),
            Action::Closed(reason) => {
                let ready = !p.session.model.is_empty();
                self.end_private();
                return Err(match reason.as_str() {
                    "model" => tr("Für den privaten Chat ein freigegebenes Modell auswählen."),
                    "unconfigured" => tr("Für private Chats ist noch kein Modell eingerichtet."),
                    "swap" => tr("Private Chats benötigen einen Server ohne Auslagerungsspeicher."),
                    "tor" => tr("Tor erfordert einen kompatiblen HTTPS-Modellserver."),
                    "vpn" => tr("Private Chats benötigen eine aktive VPN-Verbindung."),
                    "vm" => tr("Für diese Unterhaltung ist keine MicroVM verfügbar."),
                    "placement" => {
                        tr("Die gewählte Maschine stellt keinen privaten Arbeitsspeicher bereit.")
                    }
                    _ if ready => tr("Verbindung getrennt. Der private Chat wurde gelöscht."),
                    _ => tr("Privater Chat nicht verfügbar."),
                }
                .into());
            }
            Action::Discard => self.end_private(),
            Action::Frame(frame) => {
                let follow = self.scroll.max_offset().y + self.scroll.offset().y < px(40.);
                let frame = frame.map_err(|_| tr("Ungültige private Antwort"))?;
                let keys = matches!(frame, Update::Ssh { .. });
                let ready = matches!(frame, Update::Ready { .. }) && p.session.model.is_empty();
                let result = p.session.receive(frame);
                if keys {
                    let public = p.session.public_key.take();
                    if p.keys_request.take() == Some(forms::generation()) {
                        let _ = forms::panel().remove_attribute("data-loading");
                        if let Some((key, compatible)) = public {
                            let send = p.keys();
                            commands::show_keys(&key, &compatible, true, true, move || send(true));
                        } else {
                            dialogs::notice(
                                tr("SSH-Schlüssel"),
                                tr("SSH-Schlüssel nicht verfügbar."),
                            );
                        }
                    }
                } else {
                    result.map_err(|message| diagnostic(&message).to_owned())?;
                    if ready {
                        self.send_private(false);
                    }
                }
                if follow {
                    self.scroll.scroll_to_bottom()
                }
            }
        }
        Ok(())
    }
}
