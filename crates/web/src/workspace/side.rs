use super::*;
use crate::{browser::window, side::History};
use std::cell::{Cell, RefCell};
use web_sys::{CloseEvent, HtmlTextAreaElement, KeyboardEvent, MessageEvent, WebSocket};

type Notify = Rc<dyn Fn(&History, bool)>;

pub struct SideChat {
    state: Rc<RefCell<History>>,
    socket: WebSocket,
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

pub(super) fn draft() -> HtmlTextAreaElement {
    window()
        .document()
        .unwrap()
        .get_element_by_id("side-draft")
        .unwrap()
        .unchecked_into()
}

impl Workspace {
    pub(super) fn can_open_side(&self) -> bool {
        self.private.is_none()
            && self.chat.permission == "owner"
            && self.chat.can_write()
            && self
                .chat
                .agent
                .as_ref()
                .is_some_and(|agent| agent.role == "main")
    }

    pub(super) fn open_side(&mut self, initial: String) {
        if self.route == Route::Home && self.private.is_none() {
            let notify = self.web.notify.clone().unwrap();
            let title = tr("Nebenfrage zum Verlauf");
            forms::load(
                "conversationDirectory",
                json!({"editableOnly":true}),
                move |data| {
                    let choices: Vec<_> = forms::rows(&data, "conversationDirectory")
                        .iter()
                        .filter_map(|row| serde_json::from_value::<Item>(row.clone()).ok())
                        .filter(|item| valid_id(&item.id))
                        .map(|item| (item.display_name(tr), json!(item.id)))
                        .collect();
                    if choices.is_empty() {
                        dialogs::notice(title, tr("Öffne zuerst eine reguläre Unterhaltung."));
                        return;
                    }
                    Form::new(title, tr("Öffnen"), "", json!({})).choose(
                        tr("Unterhaltung"),
                        choices,
                        move |choice| {
                            if let Some(id) = choice.as_str().filter(|id| valid_id(id)) {
                                notify(Event::SideSource(id.into(), initial.clone()));
                            }
                        },
                    );
                },
            );
            return;
        }
        if self.side.is_some() {
            if !initial.is_empty() {
                draft().set_value(&initial);
            }
            let _ = draft().focus();
            return;
        }
        let Some(agent) = self.chat.agent.as_ref().filter(|_| self.can_open_side()) else {
            return;
        };
        let notify = self.web.notify.clone().unwrap();
        match SideChat::connect(
            &agent.id,
            initial,
            Rc::new(move |_, _| notify(Event::Side)),
            |_| {
                wasm_bindgen_futures::spawn_local(async {
                    if let Ok(data) = crate::browser::post("status", json!({})).await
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
                let input = draft();
                input.set_hidden(false);
                let notify = self.web.notify.clone().unwrap();
                let changed = notify.clone();
                let change = Closure::<dyn Fn()>::new(move || changed(Event::DraftChanged));
                input.set_oninput(Some(change.into_js_value().unchecked_ref()));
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
            input.set_oninput(None);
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
        input.set_disabled(state.closed);
        let status = if state.closed {
            tr("Nebenunterhaltung beendet")
        } else if !state.ready {
            tr("Verbindung wird aufgebaut …")
        } else {
            tr("Temporär und nur lesend")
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
            let mut turn = div()
                .id(SharedString::from(q.id.clone()))
                .flex()
                .flex_col()
                .gap_2()
                .flex_shrink_0()
                .child(message(tr("Du"), &q.text, true).footer(message_actions(&q.text)));
            if !q.answer.is_empty() {
                let done = i + 1 < state.entries.len() || !state.busy;
                turn = turn.child(response::answer(
                    &q.model_name,
                    &q.provider_brand,
                    q.formatted
                        .get_or_init(|| crate::markdown::parse_answer(&q.answer)),
                    done.then_some(q.answer.as_str()),
                    q.duration_millis,
                ));
            }
            history = history.child(turn);
        }
        if state.busy && state.entries.last().is_some_and(|q| q.answer.is_empty()) {
            history = if let Some(info) = &state.retry {
                history.child(response::retry(self.retry_label(info)))
            } else if state.reasoning_preview.trim().is_empty() {
                history.child(response::pending(tr("Arbeitet …")))
            } else {
                history.child(response::thinking(&state.reasoning_preview))
            };
        }
        if state.can_retry {
            history = history.child(
                control("retry-side", cx, |this| {
                    if let Some(side) = &this.side {
                        side.state
                            .borrow_mut()
                            .retry_last(|data| side.socket.send_with_str(data).is_ok());
                    }
                })
                .label(tr("Erneut versuchen")),
            );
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
                        diagnostic(&state.error).to_owned()
                    }),
            )
            .child(
                div().flex_shrink_0().mx_4().mb_4().child(composer::surface(
                    "side-composer",
                    "side-draft",
                    width - 34.,
                    SURFACE,
                    composer::toolbar("side-toolbar")
                        .content(div().flex_1())
                        .content(composer::send(
                            tr("Fragen"),
                            Glyph::ArrowUp,
                            state.ready
                                && !state.closed
                                && !state.busy
                                && !input.value().trim().is_empty(),
                            cx,
                            Self::send_side,
                        )),
                )),
            )
    }
}
