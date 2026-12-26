use super::{
    socket::{Destination, Shell},
    status,
};
use crate::browser::{label, local_path, window};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, AbortSignal, AddEventListenerOptions, Element, Event, HtmlButtonElement,
    HtmlDialogElement, KeyboardEvent, Request, RequestCache, RequestInit, RequestRedirect,
    Response, Url,
    js_sys::{Function, Uint8Array},
};

#[wasm_bindgen(inline_js = "
export async function terminalRenderer(element, input, size, signal) {
    const {createRenderer} = await import('/terminal.js');
    return createRenderer(element, input, size, signal);
}
")]
extern "C" {
    type Renderer;

    #[wasm_bindgen(catch, js_name = terminalRenderer)]
    async fn renderer(
        element: &Element,
        input: &Function,
        size: &Function,
        signal: &AbortSignal,
    ) -> Result<Renderer, JsValue>;

    #[wasm_bindgen(method)]
    fn fit(this: &Renderer);
    #[wasm_bindgen(method)]
    fn focus(this: &Renderer);
    #[wasm_bindgen(method)]
    fn destroy(this: &Renderer);
    #[wasm_bindgen(method, getter)]
    fn cols(this: &Renderer) -> u32;
    #[wasm_bindgen(method, getter)]
    fn rows(this: &Renderer) -> u32;
    #[wasm_bindgen(method, catch)]
    fn write(this: &Renderer, bytes: Uint8Array) -> Result<(), JsValue>;
}

thread_local! {
    static OPEN: RefCell<Option<Rc<Dialog>>> = const { RefCell::new(None) };
}

struct Attempt {
    cancel: AbortController,
    shell: Option<Shell>,
    renderer: Option<Renderer>,
}

impl Drop for Attempt {
    fn drop(&mut self) {
        self.cancel.abort();
        self.shell.take();
        if let Some(renderer) = self.renderer.take() {
            renderer.destroy();
        }
    }
}

struct Dialog {
    element: HtmlDialogElement,
    screen: Element,
    output: Element,
    retry: HtmlButtonElement,
    target: Destination,
    events: AbortController,
    attempt: RefCell<Option<Attempt>>,
    frame: Cell<i32>,
}

pub fn close() {
    OPEN.with_borrow_mut(|open| {
        if let Some(dialog) = open.take() {
            dialog.stop();
            dialog.element.close();
        }
    });
}

pub fn open(chat: &str) {
    show(Destination::Chat(local_path(&format!(
        "/terminal/chat/{chat}"
    ))));
}

pub fn open_private(socket: web_sys::WebSocket) {
    show(Destination::Private(socket));
}

pub fn private_frame(id: &str, frame: &Value) {
    OPEN.with_borrow(|open| {
        if let Some(dialog) = open.as_ref()
            && let Some(shell) = dialog
                .attempt
                .borrow()
                .as_ref()
                .and_then(|a| a.shell.as_ref())
        {
            shell.private_frame(id, frame);
        }
    });
}

fn show(target: Destination) {
    let win = window();
    let doc = win.document().unwrap();
    let element: HtmlDialogElement = doc.get_element_by_id("terminal").unwrap().unchecked_into();
    if element.open() {
        return;
    }
    close();
    if element.show_modal().is_err() {
        return;
    }
    let find = |s| element.query_selector(s).unwrap().unwrap();
    let screen = find("section");
    let retry: HtmlButtonElement = find("button[type=button]").unchecked_into();
    retry.set_text_content(Some(label("Neue Shell starten")));
    find("button:last-child").set_text_content(Some(label("Schließen")));
    let _ = screen.set_attribute("aria-label", label("Terminal-Ein- und Ausgabe"));
    let dialog = Rc::new(Dialog {
        screen,
        output: find("output"),
        retry,
        element,
        target,
        events: AbortController::new().unwrap(),
        attempt: RefCell::default(),
        frame: Cell::new(0),
    });
    let listen = |target: &web_sys::EventTarget,
                  name: &str,
                  capture: bool,
                  handle: fn(&Rc<Dialog>, Event)| {
        let weak = Rc::downgrade(&dialog);
        let callback = Closure::<dyn Fn(Event)>::new(move |event| {
            if let Some(dialog) = weak.upgrade() {
                handle(&dialog, event);
            }
        });
        let options = AddEventListenerOptions::new();
        options.set_signal(&dialog.events.signal());
        options.set_capture(capture);
        let _ = target.add_event_listener_with_callback_and_add_event_listener_options(
            name,
            callback.into_js_value().unchecked_ref(),
            &options,
        );
    };
    listen(&dialog.element, "close", false, |dialog, _| {
        if !dialog.element.open() {
            close();
        }
    });
    listen(&dialog.element, "cancel", false, |_, event| {
        event.prevent_default()
    });
    listen(&dialog.element, "keydown", true, |_, event| {
        keyboard(event.unchecked_into())
    });
    listen(&dialog.retry, "click", false, |dialog, _| dialog.start());
    listen(&doc, "visibilitychange", false, |dialog, _| dialog.resume());
    listen(&win, "pageshow", false, |dialog, _| dialog.resume());
    OPEN.with_borrow_mut(|open| *open = Some(dialog.clone()));
    dialog.start();
}

fn keyboard(event: KeyboardEvent) {
    let mac = window()
        .navigator()
        .platform()
        .is_ok_and(|p| p.starts_with("Mac"));
    if event.alt_key()
        && event.shift_key()
        && event.ctrl_key() == mac
        && !event.meta_key()
        && !event.is_composing()
        && event.code() == "KeyT"
    {
        event.prevent_default();
        event.stop_propagation();
        close();
    } else if mac && event.alt_key() && !event.ctrl_key() && !event.meta_key() {
        // Keep Option dead keys (including the Neo2 PageDown mapping) in the terminal.
        let key = event.key();
        let mut chars = key.chars();
        if key == "Dead"
            || (key == "PageDown" && event.shift_key())
            || (chars.next().is_some_and(|c| !c.is_control()) && chars.next().is_none())
        {
            event.stop_propagation();
        }
    }
}

impl Dialog {
    fn stop(&self) {
        self.events.abort();
        self.reset();
    }

    fn reset(&self) {
        let _ = window().cancel_animation_frame(self.frame.replace(0));
        self.attempt.take();
        self.screen.set_text_content(None);
    }

    fn start(self: &Rc<Self>) {
        self.reset();
        self.update("phase", "starting");
        let cancel = AbortController::new().unwrap();
        let signal = cancel.signal();
        self.attempt.replace(Some(Attempt {
            cancel,
            renderer: None,
            shell: None,
        }));
        let dialog = self.clone();
        spawn_local(async move {
            if dialog.connect(&signal).await.is_err() && !signal.aborted() {
                dialog.update(
                    "error",
                    label("Terminal konnte nicht initialisiert werden."),
                );
            }
        });
    }

    async fn connect(self: &Rc<Self>, signal: &AbortSignal) -> Result<(), JsValue> {
        let weak = Rc::downgrade(self);
        let input = Closure::<dyn Fn(Uint8Array)>::new(move |bytes: Uint8Array| {
            if let Some(dialog) = weak.upgrade() {
                dialog.input(&bytes.to_vec());
            }
        });
        let weak = Rc::downgrade(self);
        let size = Closure::<dyn Fn()>::new(move || {
            if let Some(dialog) = weak.upgrade() {
                dialog.fit_later();
            }
        });
        let screen = renderer(
            &self.screen,
            input.into_js_value().unchecked_ref(),
            size.into_js_value().unchecked_ref(),
            signal,
        )
        .await?;
        if signal.aborted() || !self.element.open() {
            screen.destroy();
            return Ok(());
        }
        if let Some(input) = self.screen.query_selector("textarea")? {
            input.set_attribute("aria-label", label("Terminal-Eingabe"))?;
        }
        screen.fit();
        let (cols, rows) = (screen.cols(), screen.rows());
        self.attempt.borrow_mut().as_mut().unwrap().renderer = Some(screen);
        let weak = Rc::downgrade(self);
        let on_write = weak.clone();
        let signal = signal.clone();
        let shell = Shell::open(
            &self.target,
            cols,
            rows,
            move |kind, detail| {
                if let Some(dialog) = weak.upgrade().filter(|d| d.element.open()) {
                    if kind == "diagnose" {
                        let url = detail.to_owned();
                        let signal = signal.clone();
                        spawn_local(async move {
                            let (code, body) = diagnose(&url, &signal).await.unwrap_or_default();
                            if !signal.aborted() && dialog.element.open() {
                                dialog.update("error", status::diagnosis(code, &body));
                            }
                        });
                    } else {
                        dialog.update(kind, detail);
                    }
                }
            },
            move |bytes| {
                if let Some(dialog) = on_write.upgrade()
                    && let Some(screen) = dialog
                        .attempt
                        .borrow()
                        .as_ref()
                        .and_then(|a| a.renderer.as_ref())
                {
                    screen.write(bytes)?;
                }
                Ok(())
            },
        )?;
        self.attempt.borrow_mut().as_mut().unwrap().shell = Some(shell);
        Ok(())
    }

    fn update(self: &Rc<Self>, kind: &str, detail: &str) {
        self.retry.set_hidden(!matches!(kind, "closed" | "error"));
        if let Some(text) = status::label(kind, detail) {
            self.output.set_text_content(Some(label(text)));
        } else if kind == "closed" {
            let text = format!("{} · Exit-Code {detail}", label("Terminal beendet"));
            self.output.set_text_content(Some(&text));
        } else if kind == "error" {
            self.output.set_text_content(Some(detail));
        }
        if kind == "ready"
            && let Some(attempt) = self.attempt.borrow().as_ref()
            && let Some(screen) = &attempt.renderer
        {
            screen.fit();
            screen.focus();
            self.fit_later();
        }
    }

    fn fit_later(self: &Rc<Self>) {
        if self.frame.get() != 0 {
            return;
        }
        let weak = Rc::downgrade(self);
        let callback = Closure::<dyn Fn()>::new(move || {
            if let Some(dialog) = weak.upgrade() {
                dialog.frame.set(0);
                if let Some(a) = dialog.attempt.borrow().as_ref()
                    && let (Some(shell), Some(screen)) = (&a.shell, &a.renderer)
                {
                    shell.resize(screen.cols(), screen.rows());
                }
            }
        });
        if let Ok(frame) =
            window().request_animation_frame(callback.into_js_value().unchecked_ref())
        {
            self.frame.set(frame);
        }
    }

    fn input(&self, bytes: &[u8]) {
        if let Some(shell) = self
            .attempt
            .borrow()
            .as_ref()
            .and_then(|a| a.shell.as_ref())
        {
            for chunk in bytes.chunks(16 * 1024) {
                let latin1: String = chunk.iter().copied().map(char::from).collect();
                if let Ok(encoded) = window().btoa(&latin1) {
                    shell.input(&encoded);
                }
            }
        }
    }

    fn resume(&self) {
        if let Some(shell) = self
            .attempt
            .borrow()
            .as_ref()
            .and_then(|a| a.shell.as_ref())
        {
            shell.resume();
        }
    }
}

async fn diagnose(target: &str, signal: &AbortSignal) -> Result<(u16, Value), JsValue> {
    let url = Url::new(target)?;
    url.set_protocol(if url.protocol() == "wss:" {
        "https:"
    } else {
        "http:"
    });
    let options = RequestInit::new();
    options.set_method("POST");
    options.set_cache(RequestCache::NoStore);
    options.set_redirect(RequestRedirect::Error);
    options.set_signal(Some(signal));
    let request = Request::new_with_str_and_init(&url.href(), &options)?;
    let response: Response = JsFuture::from(window().fetch_with_request(&request))
        .await?
        .dyn_into()?;
    let code = response.status();
    let body = JsFuture::from(response.text()?)
        .await?
        .as_string()
        .unwrap_or_default();
    Ok((code, serde_json::from_str(&body).unwrap_or_default()))
}
