//! Input receipts and liveness for a regular or private PTY.
use super::{INTERVAL, INVALID, LOST, Terminal};
use crate::browser::{receipt_id, window};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::prelude::*;
use web_sys::{
    BinaryType, MessageEvent, Url, WebSocket,
    js_sys::{Function, Uint8Array},
};

type Notify = Box<dyn Fn(&str, &str)>;

enum Wire {
    Chat(WebSocket, Url),
    Private(WebSocket, String),
}

impl Wire {
    fn send(&self, raw: &str) -> Result<(), JsValue> {
        match self {
            Self::Chat(socket, _) => socket.send_with_str(raw),
            Self::Private(socket, id) => {
                let frame: Value = serde_json::from_str(raw).map_err(|_| INVALID)?;
                socket.send_with_str(&json!({"type":"terminal","id":id,"frame":frame}).to_string())
            }
        }
    }

    fn ready(&self) -> bool {
        let socket = match self {
            Self::Chat(socket, _) | Self::Private(socket, _) => socket,
        };
        socket.ready_state() == WebSocket::OPEN
    }

    fn disconnect(&self) {
        if let Self::Chat(socket, _) = self {
            socket.set_onclose(None);
            socket.set_onopen(None);
            socket.set_onerror(None);
            socket.set_onmessage(None);
            let _ = socket.close();
        }
    }
}

struct Transport {
    state: RefCell<Terminal>,
    wire: Wire,
    timer: Cell<i32>,
    notify: Notify,
    write: Box<dyn Fn(Uint8Array) -> Result<(), JsValue>>,
    finished: Cell<bool>,
}

fn now() -> f64 {
    window().performance().unwrap().now()
}

pub(super) enum Destination {
    Chat(String),
    Private(WebSocket),
}

pub(super) struct Shell(Rc<Transport>);

impl Shell {
    pub fn open(
        target: &Destination,
        cols: u32,
        rows: u32,
        notify: impl Fn(&str, &str) + 'static,
        write: impl Fn(Uint8Array) -> Result<(), JsValue> + 'static,
    ) -> Result<Self, JsValue> {
        let (cols, rows) = (cols.clamp(2, 500), rows.clamp(2, 300));
        let wire = match target {
            Destination::Chat(path) => {
                let url = Url::new_with_base(path, &window().location().origin()?)?;
                url.set_protocol(if url.protocol() == "https:" {
                    "wss:"
                } else {
                    "ws:"
                });
                url.search_params().set("cols", &cols.to_string());
                url.search_params().set("rows", &rows.to_string());
                Wire::Chat(WebSocket::new(&url.href())?, url)
            }
            Destination::Private(socket) => Wire::Private(socket.clone(), receipt_id()?),
        };
        let session = Rc::new(Transport {
            state: RefCell::default(),
            wire,
            timer: Cell::default(),
            notify: Box::new(notify),
            write: Box::new(write),
            finished: Cell::default(),
        });
        let shell = Self(session);
        match &shell.0.wire {
            Wire::Chat(socket, _) => shell.0.listen(socket),
            Wire::Private(_, _) => {
                shell
                    .0
                    .wire
                    .send(&json!({"type":"open","cols":cols,"rows":rows}).to_string())?;
                shell.0.connected()?;
            }
        }
        Ok(shell)
    }

    pub fn private_frame(&self, id: &str, frame: &Value) {
        if self.0.finished.get()
            || !matches!(&self.0.wire, Wire::Private(_, active) if active == id)
        {
            return;
        }
        if frame["type"] == "output" {
            let bytes = frame["data"]
                .as_str()
                .and_then(|s| window().atob(s).ok())
                .map(|s| {
                    Uint8Array::from(s.chars().map(|c| c as u8).collect::<Vec<_>>().as_slice())
                });
            if let Some(bytes) = bytes {
                self.0.output(bytes);
            } else {
                self.0.event("error", INVALID);
            }
        } else {
            self.0.receive(&frame.to_string());
        }
    }

    pub fn input(&self, text: &str) {
        self.0.queue(|t| t.input(text));
    }
    pub fn resize(&self, cols: u32, rows: u32) {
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
        if !self.0.finished.get() && self.0.wire.ready() {
            let _ = self.0.wire.send(r#"{"type":"close"}"#);
        }
        self.0.stop();
    }
}

impl Transport {
    fn stop(&self) {
        self.finished.set(true);
        window().clear_interval_with_handle(self.timer.take());
        self.wire.disconnect();
    }

    fn event(&self, kind: &str, detail: &str) {
        if self.finished.get() {
            return;
        }
        if matches!(kind, "error" | "closed" | "diagnose") {
            if kind == "error" && self.wire.ready() {
                let _ = self.wire.send(r#"{"type":"close"}"#);
            }
            self.stop();
        }
        (self.notify)(kind, detail);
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

    fn listen(self: &Rc<Self>, socket: &WebSocket) {
        socket.set_binary_type(BinaryType::Arraybuffer);
        socket.set_onopen(Some(&self.callback(|wire| {
            if wire.connected().is_err() {
                wire.event("error", LOST);
            }
        })));
        socket.set_onclose(Some(&self.callback(|wire| wire.lost())));
        socket.set_onerror(Some(&self.callback(|wire| wire.lost())));
        let weak = Rc::downgrade(self);
        let receive = Closure::<dyn Fn(MessageEvent)>::new(move |event: MessageEvent| {
            if let Some(wire) = weak.upgrade().filter(|s| !s.finished.get()) {
                if let Some(raw) = event.data().as_string() {
                    wire.receive(&raw);
                } else {
                    wire.output(Uint8Array::new(&event.data()));
                }
            }
        });
        socket.set_onmessage(Some(receive.into_js_value().unchecked_ref()));
    }

    fn connected(self: &Rc<Self>) -> Result<(), JsValue> {
        self.state.borrow_mut().opened(now());
        self.timer.set(
            window().set_interval_with_callback_and_timeout_and_arguments_0(
                &self.callback(|w| w.probe(false)),
                INTERVAL as i32,
            )?,
        );
        self.probe(false);
        Ok(())
    }

    fn lost(&self) {
        if !self.state.borrow().opened
            && let Wire::Chat(_, url) = &self.wire
        {
            self.event("diagnose", &url.href());
        } else {
            self.event("error", LOST);
        }
    }

    fn probe(&self, resume: bool) {
        if !self.wire.ready() || self.finished.get() {
            return;
        }
        let paused = resume || window().document().unwrap().hidden();
        let healthy = self.state.borrow_mut().probe(now(), paused);
        if !healthy || self.wire.send(r#"{"type":"ping"}"#).is_err() {
            self.lost();
        }
    }

    fn receive(&self, raw: &str) {
        let action = self.state.borrow_mut().receive(raw, now());
        if let Some((kind, detail)) = action {
            self.event(kind, &detail);
        }
        self.flush();
    }

    fn output(&self, bytes: Uint8Array) {
        if (self.write)(bytes).is_err() {
            self.event("error", INVALID);
        }
    }

    fn queue(&self, add: impl FnOnce(&mut Terminal) -> bool) {
        if self.finished.get() {
            return;
        }
        if !add(&mut self.state.borrow_mut()) {
            self.event(
                "error",
                "Zu viele ausstehende Terminal-Eingaben. Verbindung beendet.",
            );
        } else {
            self.flush();
        }
    }

    fn flush(&self) {
        if !self.wire.ready() || self.finished.get() {
            return;
        }
        loop {
            let Some(frame) = self.state.borrow_mut().take() else {
                return;
            };
            if self.wire.send(&frame).is_err() {
                return self.lost();
            }
        }
    }
}
