use super::*;
use crate::{browser::window, side::History};
use std::cell::{Cell, RefCell};
use web_sys::{
    CloseEvent, HtmlTextAreaElement, KeyboardEvent, MessageEvent, WebSocket, js_sys::Function,
};

type Notify = Rc<dyn Fn(&History, bool)>;

#[wasm_bindgen]
pub struct SideChat {
    state: Rc<RefCell<History>>,
    socket: WebSocket,
    notify: Notify,
    hide: Closure<dyn Fn()>,
}

impl SideChat {
    fn connect(
        id: &str,
        initial: String,
        notify: Notify,
        expired: impl Fn(&str) + 'static,
    ) -> Result<Self, &'static str> {
        if !valid_id(id) {
            return Err(tr("Ungültige Unterhaltung"));
        }
        let path = crate::browser::local_path(&format!("/side/{id}"));
        let socket = WebSocket::new(&path).map_err(|_| tr("Nebenfrage fehlgeschlagen."))?;
        let state = Rc::new(RefCell::new(History::default()));
        let opened = Rc::new(Cell::new(false));
        let (s, emit, channel) = (state.clone(), notify.clone(), socket.clone());
        let initial = Cell::new(initial);
        let message = Closure::<dyn Fn(MessageEvent)>::new(move |event: MessageEvent| {
            let mut s = s.borrow_mut();
            if s.closed {
                return;
            }
            let ready = s.ready;
            if let Some(frame) = event
                .data()
                .as_string()
                .and_then(|v| serde_json::from_str(&v).ok())
            {
                s.receive(frame);
            } else {
                s.invalid();
            }
            if s.closed {
                let _ = channel.close();
            }
            if !ready && s.ready {
                s.ask(&initial.take(), |value| {
                    channel.send_with_str(value).is_ok()
                });
            }
            emit(&s, false)
        });
        socket.set_onmessage(Some(message.into_js_value().unchecked_ref()));
        let flag = opened.clone();
        let open = Closure::<dyn Fn()>::new(move || flag.set(true));
        socket.set_onopen(Some(open.into_js_value().unchecked_ref()));
        let (s, emit) = (state.clone(), notify.clone());
        let closed = Closure::<dyn Fn(CloseEvent)>::new(move |e: CloseEvent| {
            let mut s = s.borrow_mut();
            if !s.closed {
                s.close();
                emit(&s, false);
                if e.code() == 4401 || !opened.get() {
                    expired(&path)
                }
            }
        });
        socket.set_onclose(Some(closed.into_js_value().unchecked_ref()));
        let (s, emit, channel) = (state.clone(), notify.clone(), socket.clone());
        let hide = Closure::<dyn Fn()>::new(move || {
            let _ = channel.close();
            let mut s = s.borrow_mut();
            s.close();
            emit(&s, false)
        });
        let _ =
            window().add_event_listener_with_callback("pagehide", hide.as_ref().unchecked_ref());
        Ok(Self {
            state,
            socket,
            notify,
            hide,
        })
    }
    fn send(&self, text: &str) -> bool {
        self.state
            .borrow_mut()
            .ask(text, |data| self.socket.send_with_str(data).is_ok())
    }
}
impl Drop for SideChat {
    fn drop(&mut self) {
        self.socket.set_onmessage(None);
        self.socket.set_onopen(None);
        self.socket.set_onclose(None);
        let _ = self.socket.close();
        let _ = window()
            .remove_event_listener_with_callback("pagehide", self.hide.as_ref().unchecked_ref());
    }
}

#[wasm_bindgen]
impl SideChat {
    pub fn open(
        id: &str,
        initial: String,
        notify: Function,
        expired: Function,
    ) -> Result<SideChat, JsValue> {
        let publish = move |s: &History, sent: bool| {
            let mut view = json!({
                "ready":s.ready,"closed":s.closed,"busy":s.busy,"error":s.error,"sent":sent
            });
            if let Some(q) = s.entries.last() {
                view["index"] = json!(s.entries.len() - 1);
                view["item"] = json!({"id":q.id,"question":q.text,"answer":q.answer});
            }
            let _ = notify.call1(&JsValue::NULL, &view.to_string().into());
        };
        Self::connect(id, initial, Rc::new(publish), move |path| {
            let _ = expired.call1(&JsValue::NULL, &path.into());
        })
        .map_err(Into::into)
    }

    pub fn submit(&self, text: &str) {
        let sent = self.send(text);
        (self.notify)(&self.state.borrow(), sent)
    }
}

fn draft() -> HtmlTextAreaElement {
    window()
        .document()
        .unwrap()
        .get_element_by_id("side-draft")
        .unwrap()
        .unchecked_into()
}

impl Workspace {
    pub(super) fn open_side(&mut self, initial: String) {
        if self.side.is_some() {
            if !initial.is_empty() {
                draft().set_value(&initial);
            }
            let _ = draft().focus();
            return;
        }
        let Some(agent) = self
            .chat
            .agent
            .as_ref()
            .filter(|_| self.chat.can_write() && self.private.is_none())
        else {
            return;
        };
        let notify = self.web.notify.clone().unwrap();
        match SideChat::connect(
            &agent.id,
            initial,
            Rc::new(move |_, _| notify(Event::Side)),
            |_| {
                wasm_bindgen_futures::spawn_local(async {
                    if let Ok(data) =
                        crate::browser::post("{status{authenticated}}", json!({})).await
                        && data["status"]["authenticated"] == false
                    {
                        forms::reload(Value::Null)
                    }
                })
            },
        ) {
            Ok(side) => {
                self.side = Some(side);
                self.side_scroll = ScrollHandle::default();
                self.actions = false;
                let input = draft();
                input.set_hidden(false);
                let notify = self.web.notify.clone().unwrap();
                let key = Closure::<dyn Fn(KeyboardEvent)>::new(move |event: KeyboardEvent| {
                    if !event.is_composing()
                        && !event.shift_key()
                        && matches!(event.key().as_str(), "Escape" | "Enter")
                    {
                        event.prevent_default();
                        notify(Event::SideInput(event.key() == "Enter"))
                    }
                });
                input.set_onkeydown(Some(key.into_js_value().unchecked_ref()));
                let _ = input.focus();
            }
            Err(why) => self.error = Some(why.into()),
        }
    }

    pub(super) fn close_side(&mut self) {
        if self.side.take().is_some() {
            let input = draft();
            input.set_value("");
            input.set_onkeydown(None);
            input.set_hidden(true);
        }
    }

    pub(super) fn send_side(&mut self) {
        if self.side.as_ref().is_some_and(|s| s.send(&draft().value())) {
            draft().set_value("");
            self.side_scroll.scroll_to_bottom()
        }
    }

    pub(super) fn side_panel(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let side = self.side.as_ref().unwrap();
        let state = side.state.borrow();
        let input = draft();
        let _ = input
            .style()
            .set_property("width", &format!("{}px", (width - 137.).max(60.)));
        input.set_disabled(state.closed);
        let status = if state.closed {
            tr("Nebenunterhaltung beendet")
        } else if !state.ready {
            tr("Verbindung wird aufgebaut …")
        } else if state.busy {
            tr("Zentrale arbeitet …")
        } else {
            tr("Nur lesend · temporär")
        };
        let mut history = div()
            .id("side-history")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.side_scroll)
            .gap_2()
            .px_3()
            .py_2();
        for (i, q) in state.entries.iter().enumerate() {
            history = history.child(message(tr("Du"), &q.text, true));
            if !q.answer.is_empty() {
                let done = i + 1 < state.entries.len() || !state.busy;
                history = history.child(
                    div()
                        .id(SharedString::from(q.id.clone()))
                        .flex_shrink_0()
                        .child(response::answer(
                            q.formatted
                                .get_or_init(|| crate::markdown::parse(&q.answer)),
                            done.then_some(&q.answer),
                        )),
                );
            }
        }
        div()
            .id("side")
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(color(LINE))
            .bg(color(SURFACE))
            .child(
                div()
                    .h(px(68.))
                    .flex_shrink_0()
                    .flex()
                    .px_4()
                    .items_center()
                    .justify_between()
                    .child(tr("Nebenfrage"))
                    .child(button(tr("Schließen"), false, cx, Self::close_side)),
            )
            .child(history)
            .child(
                div()
                    .px_4()
                    .py_1()
                    .text_sm()
                    .text_color(color(MUTED))
                    .child(if state.error.is_empty() {
                        status.to_owned()
                    } else {
                        state.error.clone()
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .h(px(74.))
                    .mx_4()
                    .mb_4()
                    .items_center()
                    .justify_end()
                    .rounded_lg()
                    .border_1()
                    .border_color(color(LINE))
                    .px_3()
                    .when(!state.closed, |d| {
                        d.child(button(tr("Fragen"), true, cx, Self::send_side))
                    }),
            )
    }
}
