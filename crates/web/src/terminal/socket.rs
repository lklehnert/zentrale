//! The terminal owns its socket, timers and byte cursor. Drop it before
//! mounting another shell. Late browser events never borrow a new session.
use super::{INTERVAL, INVALID, LOST, Terminal};
use crate::browser::{receipt_id, window};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::prelude::*;
use web_sys::{
    BinaryType, MessageEvent, Url, WebSocket,
    js_sys::{Function, Uint8Array},
};

struct Transport {
    state: RefCell<Terminal>,
    url: Url,
    socket: RefCell<Option<WebSocket>>,
    timer: Cell<i32>,
    notify: Function,
    write: Function,
    finished: Cell<bool>,
}

fn now() -> f64 {
    window().performance().unwrap().now()
}

#[wasm_bindgen]
pub struct Shell(Rc<Transport>);

#[wasm_bindgen]
impl Shell {
    pub fn open(url: Url, notify: Function, write: Function) -> Result<Self, JsValue> {
        if !url.pathname().contains("/terminal/chat/") {
            url.search_params().set("session", &receipt_id()?);
        }
        let wire = Rc::new(Transport {
            state: RefCell::new(Terminal::begin()),
            url,
            socket: RefCell::default(),
            timer: Cell::default(),
            notify,
            write,
            finished: Cell::default(),
        });
        wire.connect()?;
        Ok(Self(wire))
    }
    pub fn input(&self, text: &str) {
        self.0.queue(|t| t.input(text));
    }
    pub fn resize(&self, cols: u32, rows: u32) {
        self.0
            .url
            .search_params()
            .set("cols", &cols.clamp(2, 500).to_string());
        self.0
            .url
            .search_params()
            .set("rows", &rows.clamp(2, 300).to_string());
        self.0.queue(|t| t.resize(cols, rows));
    }
    pub fn resume(&self) {
        if !window().document().unwrap().hidden() {
            self.0.probe(true)
        }
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        if let Some(s) = self
            .0
            .socket
            .borrow()
            .as_ref()
            .filter(|s| s.ready_state() == WebSocket::OPEN)
        {
            let _ = s.send_with_str(r#"{"type":"close"}"#);
        }
        self.0.finished.set(true);
        self.0.disconnect();
    }
}

impl Transport {
    fn disconnect(&self) {
        // Timeouts and intervals share a single browser timer ID space.
        window().clear_timeout_with_handle(self.timer.take());
        let Some(socket) = self.socket.take() else {
            return;
        };
        socket.set_onclose(None);
        socket.set_onopen(None);
        socket.set_onerror(None);
        socket.set_onmessage(None);
        let _ = socket.close();
    }
    fn event(&self, kind: &str, detail: &str) {
        if self.finished.get() {
            return;
        }
        if matches!(kind, "error" | "closed" | "diagnose") {
            self.finished.set(true);
            self.disconnect();
        }
        let _ = self
            .notify
            .call2(&JsValue::NULL, &kind.into(), &detail.into());
    }
    fn callback(self: &Rc<Self>, action: fn(&Rc<Self>)) -> Function {
        let weak = Rc::downgrade(self);
        Closure::<dyn Fn()>::new(move || {
            if let Some(wire) = weak.upgrade().filter(|s| !s.finished.get()) {
                action(&wire)
            }
        })
        .into_js_value()
        .unchecked_into()
    }
    fn connect(self: &Rc<Self>) -> Result<(), JsValue> {
        if self.url.search_params().has("session") {
            self.url
                .search_params()
                .set("cursor", &self.state.borrow().cursor().to_string());
        }
        let socket = WebSocket::new(&self.url.href())?;
        socket.set_binary_type(BinaryType::Arraybuffer);
        socket.set_onopen(Some(&self.callback(|wire| {
            wire.state.borrow_mut().opened(now());
            let interval = window().set_interval_with_callback_and_timeout_and_arguments_0(
                &wire.callback(|w| w.probe(false)),
                INTERVAL as i32,
            );
            match interval {
                Ok(id) => {
                    wire.timer.set(id);
                    wire.probe(false)
                }
                Err(_) => wire.event("error", LOST),
            }
        })));
        socket.set_onclose(Some(&self.callback(Self::lost)));
        socket.set_onerror(Some(&self.callback(Self::lost)));
        let weak = Rc::downgrade(self);
        let receive = Closure::<dyn Fn(MessageEvent)>::new(move |event: MessageEvent| {
            if let Some(wire) = weak.upgrade().filter(|s| !s.finished.get()) {
                wire.receive(event.data())
            }
        });
        socket.set_onmessage(Some(receive.into_js_value().unchecked_ref()));
        self.socket.replace(Some(socket));
        Ok(())
    }
    fn lost(self: &Rc<Self>) {
        if self.socket.borrow().is_none() {
            return;
        }
        self.disconnect();
        if !self.state.borrow().opened {
            self.event("diagnose", &self.url.href());
            return;
        }
        if !self.url.search_params().has("session") {
            return self.event("error", LOST);
        }
        let delay = self.state.borrow_mut().reconnect(now());
        if delay == 0 {
            return self.event("error", LOST);
        }
        self.event("phase", "connecting");
        let retry = self.callback(|wire| {
            if wire.connect().is_err() {
                wire.event("error", LOST)
            }
        });
        match window().set_timeout_with_callback_and_timeout_and_arguments_0(&retry, delay as i32) {
            Ok(id) => self.timer.set(id),
            Err(_) => self.event("error", LOST),
        }
    }
    fn probe(self: &Rc<Self>, resume: bool) {
        let Some(s) = self
            .socket
            .borrow()
            .clone()
            .filter(|s| s.ready_state() == WebSocket::OPEN)
        else {
            return;
        };
        let paused = resume || window().document().unwrap().hidden();
        let healthy = self.state.borrow_mut().probe(now(), paused);
        if !healthy || s.send_with_str(r#"{"type":"ping"}"#).is_err() {
            self.lost()
        }
    }
    fn receive(self: &Rc<Self>, data: JsValue) {
        if let Some(raw) = data.as_string() {
            let action = self.state.borrow_mut().receive(&raw, now());
            if let Some((kind, detail)) = action {
                self.event(kind, &detail);
            }
            self.flush();
        } else {
            let bytes = Uint8Array::new(&data);
            if self.write.call1(&JsValue::NULL, &bytes).is_err() {
                return self.event("error", INVALID);
            }
            self.state.borrow_mut().output(bytes.length() as usize);
        }
    }
    fn queue(self: &Rc<Self>, add: impl FnOnce(&mut Terminal) -> bool) {
        if self.finished.get() {
            return;
        }
        if !add(&mut self.state.borrow_mut()) {
            self.event(
                "error",
                "Zu viele ausstehende Terminal-Eingaben. Verbindung beendet.",
            );
        } else {
            self.flush()
        }
    }
    fn flush(self: &Rc<Self>) {
        let Some(s) = self
            .socket
            .borrow()
            .clone()
            .filter(|s| s.ready_state() == WebSocket::OPEN)
        else {
            return;
        };
        loop {
            let Some(frame) = self.state.borrow_mut().take() else {
                return;
            };
            if s.send_with_str(&frame).is_err() {
                return self.lost();
            }
        }
    }
}
