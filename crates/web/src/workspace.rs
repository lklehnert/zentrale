use crate::browser::label as tr;
mod actions;
mod activity;
mod catalog;
mod commands;
mod create;
mod editor;
mod export;
mod files;
mod git;
mod goals;
mod huggingface;
mod keys;
mod legacy;
mod login;
mod machines;
mod menu;
mod models;
mod palette;
pub(super) mod private_chat;
mod providers;
mod report;
mod response;
mod review;
mod settings;
mod sharing;
mod side;
use crate::browser::{Browser, Event, Upload, download, location, navigate, receipt_id};
use crate::conversation::*;
use crate::forms::{self, Form};
use gpui::{App, Context, ScrollHandle, SharedString, Window, div, prelude::*, px};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use zentrale_engine::attachments::{self, Limit};

const INDEX: &str = "{chats:conversationDirectory(sidebar:true){id name projectId role status chatNamed chatPinned}}";
macro_rules! transcript {
    ($prefix:literal,$suffix:literal) => {
        concat!(
            $prefix,
            "{id role content createdAt callId toolName toolCommand attachments{id name mimeType}
            activities{name arguments content justification network}
            change{path patch notice added removed truncated} changes{path patch notice added removed truncated}}",
            $suffix
        )
    };
}
pub const OLDER: &str = transcript!(
    "query($id:String!,$before:String!){messages:recentMessages(agentId:$id,beforeId:$before)",
    "}"
);
const CHAT: &str = transcript!(
    "query($id:String!, $legacy:String) {
    conversation(id:$id,legacy:$legacy) {
      permission archived workspaceName
      agent { id name status role parentId approverId error chatNamed chatPinned requireVpn projectId taskSources {url title description} }
      conversationModels { main { modelId reasoningLevel providerKind } }
      agentRunState { phase }
      messages ",
    "goal { id objective status reason evidence }
      jobs { id status command startedAt }
      questions { id title options mode status }
      agentInputs { id text status deliveredAt attachments {id name} }
    }}"
);
const CANCEL: &str = "mutation($agentId:String!,$id:String!){cancelInput(agentId:$agentId,id:$id)}";
const ANSWER: &str = "mutation($id:String!,$text:String!,$status:String!){
    answerQuestion(id:$id,answer:$text,status:$status)}";
use crate::outbox::{Outbox, SUBMIT, Status, Update};
const STOP: &str =
    "mutation($agentId:String!,$goalId:String){stopAgent(agentId:$agentId,goalId:$goalId)}";
const RESUME: &str =
    "mutation($agentId:String!,$goalId:String){resumeInputs(agentId:$agentId,goalId:$goalId)}";

type Tone = (u32, u32);
fn color(tone: Tone) -> gpui::Rgba {
    gpui::rgb(if crate::appearance::current().dark {
        tone.1
    } else {
        tone.0
    })
}
const BACKGROUND: Tone = (0xfafbf9, 0x101915);
const INK: Tone = (0x172924, 0xeef7f3);
const MUTED: Tone = (0x5d706b, 0xb0c3ba);
const LINE: Tone = (0xdce3df, 0x37594d);
const TEAL: Tone = (0x006854, 0x8de1c7);
const TINT: Tone = (0xd9eee7, 0x204b40);
const SURFACE: Tone = (0xffffff, 0x17241f);
const NAVIGATION: Tone = (0xf0f3f0, 0x13201b);
const CODE: Tone = (0xeff4f1, 0x273b32);
const SIDE: f32 = 264.;

#[derive(Default)]
struct Workspace {
    account: Value,
    route: Route,
    index: Index,
    chat: Conversation,
    visit: Option<goals::Visit>,
    side: Option<side::SideChat>,
    side_scroll: ScrollHandle,
    private: Option<private_chat::PrivateChat>,
    replying: Option<String>,
    live: Streams,
    error: Option<String>,
    offline: bool,
    pending: Option<Value>,
    outbox: Outbox,
    uploads: HashMap<String, Vec<Upload>>,
    web: Browser,
    generation: u64,
    menu: bool,
    loading_page: bool,
    actions: bool,
    settings_open: bool,
    command: String,
    scroll: ScrollHandle,
}

impl Workspace {
    fn receive(&mut self, event: Event) -> Result<(), Box<dyn std::error::Error>> {
        match event {
            Event::Private(owner, action) => self.private_event(owner, action)?,
            Event::Command(prefix) => self.command = prefix,
            Event::Palette => self.directory(),
            Event::Appearance => (),
            Event::QuickAction(key) => self.quick_action(&key),
            Event::Side => {
                if self.side_scroll.max_offset().y + self.side_scroll.offset().y < px(40.) {
                    self.side_scroll.scroll_to_bottom();
                }
            }
            Event::SideInput(true) => self.send_side(),
            Event::SideInput(false) => self.close_side(),
            Event::Route => {
                self.close_side();
                forms::close();
                if let Some(dialog) = crate::browser::window()
                    .document()
                    .unwrap()
                    .get_element_by_id("terminal")
                {
                    dialog
                        .unchecked_into::<web_sys::HtmlDialogElement>()
                        .close();
                }
                self.command.clear();
                self.end_private();
                self.web
                    .send(json!({"type":"unsubscribe","requestId":self.generation.to_string()}));
                self.generation += 1;
                self.route = Route::parse(&location());
                self.chat = Conversation::default();
                self.visit = None;
                self.replying = None;
                self.error = None;
                self.menu = false;
                self.actions = false;
                self.settings_open = false;
                self.loading_page = false;
                self.scroll = ScrollHandle::default();
                self.watch();
            }
            Event::Connected => {
                self.offline = false;
                self.web.connected();
                self.outbox.flush();
                self.web.send(
                    json!({"type":"subscribe","requestId":"index","query":INDEX,"variables":{}}),
                );
                self.watch();
            }
            Event::Disconnected => {
                self.offline = true;
                self.live = Streams::default();
                self.web.reconnect(self.account["id"].clone());
            }
            Event::Reconnect => self.web.open()?,
            Event::Message(raw) => {
                let follow = self.scroll.max_offset().y + self.scroll.offset().y < px(40.);
                let mut event: Value = serde_json::from_str(&raw)?;
                match event["type"].as_str().unwrap_or("") {
                    "query_result" => {
                        if crate::watch::receive(&mut event) {
                            return Ok(());
                        }
                        let index = event["requestId"] == "index";
                        if !index
                            && event["requestId"].as_str().and_then(|s| s.parse().ok())
                                != Some(self.generation)
                        {
                            return Ok(());
                        }
                        if let Some(message) = event["result"]["errors"][0]["message"].as_str() {
                            if !index {
                                self.close_side();
                                self.chat = Conversation::default();
                                self.refresh_status();
                            }
                            return Err(message.to_owned().into());
                        }
                        let mut data = event["result"]["data"].take();
                        if index {
                            self.index = serde_json::from_value(data)?;
                            return Ok(());
                        }
                        let chat: Conversation =
                            serde_json::from_value(data["conversation"].take())?;
                        if matches!(self.route, Route::Legacy(..))
                            && let Some(agent) = &chat.agent
                            && valid_id(&agent.id)
                        {
                            crate::browser::window()
                                .location()
                                .replace(&Route::Chat(agent.id.clone()).path())
                                .map_err(|_| tr("Ungültiger Link"))?;
                            return Ok(());
                        }
                        if !chat
                            .open_questions()
                            .any(|q| Some(&q.id) == self.replying.as_ref())
                        {
                            self.replying = None;
                        }
                        let opening = self.chat.agent.is_none()
                            && chat.agent.as_ref().is_some_and(|a| a.role == "approver");
                        if let Some(agent) = &chat.agent {
                            self.outbox.acknowledge(
                                &agent.id,
                                chat.agent_inputs.iter().map(|m| m.id.clone()).chain(
                                    chat.messages
                                        .iter()
                                        .filter(|m| m.role == "user")
                                        .map(|m| m.id.clone()),
                                ),
                            );
                        }
                        self.chat.replace_recent(chat);
                        self.refresh_status();
                        if opening {
                            self.review_history();
                        }
                        if !self.chat.can_write() {
                            self.close_side();
                        }
                    }
                    "response" | "response_preview" => {
                        if let Some(data) = event["data"].as_str() {
                            self.live.receive(serde_json::from_str(data)?);
                        }
                    }
                    "response_reset" => self.live = Streams::default(),
                    _ => return Ok(()),
                }
                if follow && self.private.is_none() {
                    self.scroll.scroll_to_bottom();
                }
            }
            Event::Page(generation, before, result) => {
                if generation != self.generation {
                    return Ok(());
                }
                self.loading_page = false;
                let page: Conversation = serde_json::from_value(result?)?;
                let count = page.messages.len();
                if self.chat.append_page(&before, page.messages) && count > 0 {
                    self.scroll.scroll_to_top_of_item(count.saturating_sub(1));
                    self.refresh_status();
                }
            }
            Event::Recall(key) => {
                if self.replying.is_none() && self.command.is_empty() {
                    let chat = self
                        .private
                        .as_ref()
                        .map_or(&self.chat, |p| &p.session.chat);
                    self.web.composer.borrow().recall(key, chat)
                }
            }
            Event::Submit(queue) => self.compose(queue),
            Event::Selected(owner, files) => {
                if self.pending.is_some() || files.is_empty() {
                    return Ok(());
                }
                let draft = if let Some(p) = &mut self.private {
                    if owner != p.owner || !p.session.vm || p.locked() {
                        return Ok(());
                    }
                    if files.len() != 1 || !p.uploads.is_empty() {
                        return Err(tr("Eine Datei pro privater Nachricht möglich.").into());
                    }
                    &mut p.uploads
                } else if valid_id(&owner) {
                    self.uploads.entry(owner).or_default()
                } else {
                    return Ok(());
                };
                let sizes = draft
                    .iter()
                    .map(|u| &u.file)
                    .chain(&files)
                    .map(|file| file.size() as i64);
                match attachments::check(sizes) {
                    Limit::Count => return Err(tr("Höchstens 30 Dateien pro Nachricht").into()),
                    Limit::File => {
                        return Err(tr("Eine Datei darf höchstens 25 MiB groß sein").into());
                    }
                    Limit::Total => {
                        return Err(
                            tr("Alle Dateien zusammen dürfen höchstens 100 MiB groß sein").into(),
                        );
                    }
                    Limit::Allowed => {}
                }
                if files
                    .iter()
                    .any(|f| attachments::filename(&f.name()).is_none())
                {
                    return Err(tr("Ungültiger Dateiname").into());
                }
                draft.extend(
                    files
                        .into_iter()
                        .map(Upload::new)
                        .collect::<Result<Vec<_>, _>>()?,
                );
                self.error = None;
            }
            Event::Delivery(update) => match update {
                Update::SignIn => {
                    let _ = crate::browser::window().location().reload();
                }
                Update::Accepted => self.scroll.scroll_to_bottom(),
                Update::Offline | Update::Changed => {}
            },
            Event::Uploaded(result) => {
                let args = self.pending.take().unwrap_or_default();
                let files = result?;
                if let (Some(owner), Some(text), Some(mode)) = (
                    args["agentId"].as_str(),
                    args["text"].as_str(),
                    args["mode"].as_str(),
                ) {
                    self.outbox.send(owner, text, mode, files)?;
                    self.web.clear(owner, text);
                    self.uploads.remove(owner);
                    self.scroll.scroll_to_bottom();
                }
            }
            Event::Finished(result) => {
                let args = self.pending.take().unwrap_or_default();
                let result = result?;
                self.error = None;
                if let Some(id) = result["createConversation"]["id"].as_str() {
                    navigate(&Route::Chat(id.into()).path());
                } else if result["answerQuestion"] == true
                    && let Some(id) = args["id"].as_str()
                {
                    self.web.clear(
                        &format!("answer/{id}"),
                        args["text"].as_str().unwrap_or_default(),
                    );
                }
            }
        }
        Ok(())
    }

    fn watch(&self) {
        let variables = match &self.route {
            Route::Home => return,
            Route::Chat(id) => json!({"id":id}),
            Route::Legacy(group, id) => json!({"id":id,"legacy":group}),
        };
        self.web.send(json!({"type":"subscribe","requestId":self.generation.to_string(),"query":CHAT,"variables":variables}));
    }

    fn request(&mut self, query: &'static str, args: Value) {
        if self.pending.is_some() || self.offline {
            return;
        }
        self.pending = Some(args.clone());
        self.error = None;
        self.web.mutate(query, args);
    }

    fn compose(&mut self, queue: bool) {
        if self.run_command() {
            return;
        }
        if self.private.is_some() {
            self.send_private(false);
            return;
        }
        let (owner, text) = self.web.draft();
        if self.pending.is_some() || self.offline || owner.is_empty() {
            return;
        }
        if let Some(id) = self.replying.clone() {
            if owner == format!("answer/{id}") && !text.trim().is_empty() {
                self.answer(&id, &text);
            }
            return;
        }
        if self.chat.agent.as_ref().map(|a| a.id.as_str()) != Some(owner) {
            return;
        }
        let mode = if queue { "queue" } else { "steer" };
        let files = self.uploads.get(owner).cloned().unwrap_or_default();
        if text.trim().is_empty() && files.is_empty() {
            return;
        }
        self.error = None;
        if files.is_empty() {
            match self.outbox.send(owner, &text, mode, Vec::new()) {
                Ok(()) => {
                    let owner = owner.to_owned();
                    self.web.clear(&owner, &text);
                    self.scroll.scroll_to_bottom();
                }
                Err(message) => self.error = Some(message),
            }
        } else {
            self.pending = Some(json!({"agentId":owner,"text":text,"mode":mode}));
            self.web.prepare(
                owner.into(),
                self.account["id"].as_str().unwrap_or_default().into(),
                files,
            );
        }
    }

    fn older(&mut self) {
        if !self.loading_page
            && self.chat.more
            && let (Some(agent), Some(oldest)) = (&self.chat.agent, self.chat.messages.last())
        {
            self.loading_page = true;
            self.web.older(self.generation, &agent.id, &oldest.id);
        }
    }

    fn account(&mut self) {
        self.end_private();
        let user = self.account["username"].as_str().unwrap_or("").to_owned();
        Form::new(&user, tr("Abmelden"), "mutation{logout}", json!({}))
            .note(tr(
                "Die Sitzung wird in diesem Browser beendet. Ungesendete Entwürfe gehen verloren.",
            ))
            .show(forms::reload);
    }

    fn classic(&self) {
        let route = match (&self.chat.agent, &self.route) {
            (Some(a), Route::Chat(id)) if !a.project_id.is_empty() => {
                Route::Legacy(a.project_id.clone(), id.clone())
            }
            _ => self.route.clone(),
        };
        navigate(&format!("/classic/{}", route.path()));
    }

    fn answer(&mut self, id: &str, text: &str) {
        let status = if text.is_empty() {
            "dismissed"
        } else {
            "answered"
        };
        if let Err(message) = zentrale_engine::receipt::validate_answer(status, text) {
            self.error = Some(message.to_owned());
            return;
        }
        let args = json!({"id": id, "text": text, "status": status});
        self.request(ANSWER, args);
    }

    fn new_chat(&mut self) {
        self.end_private();
        self.request("mutation {createConversation {id}}", json!({}));
    }

    fn question(&self, question: &Question, cx: &mut Context<Self>) -> impl IntoElement {
        let id = question.id.clone();
        let mut card =
            div()
                .id(SharedString::from(id.clone()))
                .flex()
                .flex_col()
                .gap_2()
                .flex_shrink_0()
                .p_4()
                .rounded_lg()
                .bg(color(TINT))
                .child(div().text_sm().text_color(color(TEAL)).child(
                    if question.mode == "advisory" {
                        tr("Rückfrage · Arbeit läuft weiter")
                    } else {
                        tr("Antwort erforderlich")
                    },
                ))
                .child(question.title.clone());
        for option in &question.options {
            let (id, value) = (id.clone(), option.clone());
            card = card.child(button(value.clone(), false, cx, move |this| {
                this.answer(&id, &value)
            }));
        }
        let reply = id.clone();
        card.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(button(tr("Eigene Antwort"), true, cx, move |this| {
                    this.replying = Some(reply.clone())
                }))
                .child(button(tr("Verwerfen"), false, cx, move |this| {
                    this.answer(&id, "")
                })),
        )
    }

    fn select_chat(&mut self, path: &str) {
        self.menu = false;
        self.settings_open = false;
        self.end_private();
        navigate(path);
    }

    fn row(&self, item: &Item, route: Route, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.private.is_none() && route == self.route;
        let path = route.path();
        div()
            .id(SharedString::from(path.clone()))
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded_md()
            .cursor_pointer()
            .flex_shrink_0()
            .bg(color(if active { TINT } else { NAVIGATION }))
            .hover(|s| s.bg(color((0xe0e9e5, 0x284136))))
            .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(color(
                match item.status.as_str() {
                    "running" | "waiting" => (0x079777, 0x5fddaf),
                    "error" => (0xbb5036, 0xff9f84),
                    _ if active => TEAL,
                    _ => (0xb5c3be, 0x657a70),
                },
            )))
            .child(
                div()
                    .text_ellipsis()
                    .overflow_hidden()
                    .child(item.display_name(tr)),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_chat(&path);
                cx.notify()
            }))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("navigation")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_1();
        for (pinned, label) in [(true, tr("Angeheftet")), (false, tr("Unterhaltungen"))] {
            let mut rows = self
                .index
                .chats
                .iter()
                .filter(|item| item.chat_pinned == pinned && item.role == "main")
                .peekable();
            if rows.peek().is_none() {
                continue;
            }
            list = list.child(section(label));
            for item in rows {
                let route = Route::Chat(item.id.clone());
                list = list.child(self.row(item, route, cx));
            }
        }
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(SIDE))
            .h_full()
            .bg(color(NAVIGATION))
            .p_3()
            .gap_2()
            .border_r_1()
            .border_color(color(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .child(
                        div()
                            .bg(color(TEAL))
                            .text_color(color(SURFACE))
                            .text_lg()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .child("Z"),
                    )
                    .child(div().text_xl().child("Zentrale")),
            )
            .child(button(tr("+  Neuer Chat"), true, cx, Self::new_chat))
            .when(!self.settings_open && self.private.is_none(), |d| {
                d.child(button(tr("Privater Chat"), false, cx, Self::start_private))
            })
            .when(self.settings_open, |d| d.child(self.settings(cx)))
            .when(!self.settings_open, |d| {
                d.child(list.child(button(
                    tr("Suchen   ⌘ / Strg + K"),
                    false,
                    cx,
                    Self::directory,
                )))
            })
            .child(button(
                if self.settings_open {
                    tr("Zurück zu Unterhaltungen")
                } else {
                    tr("Einstellungen")
                },
                false,
                cx,
                |this| {
                    this.end_private();
                    this.settings_open = !this.settings_open
                },
            ))
            .child(button(
                format!(
                    "{} · {}",
                    tr("Konto"),
                    self.account["username"].as_str().unwrap_or("")
                ),
                false,
                cx,
                Self::account,
            ))
            .child(button(tr("Alle Funktionen"), false, cx, |this| {
                this.classic()
            }))
    }
}

fn section(label: &'static str) -> impl IntoElement {
    div()
        .mt_4()
        .px_3()
        .py_1()
        .text_xs()
        .text_color(color(MUTED))
        .child(label.to_uppercase())
}

fn button(
    label: impl Into<SharedString>,
    primary: bool,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> impl IntoElement {
    let label = label.into();
    div()
        .id(label.clone())
        .max_w_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .px_3()
        .py_2()
        .text_sm()
        .flex_shrink_0()
        .bg(color(if primary { TEAL } else { SURFACE }))
        .text_color(color(if primary { SURFACE } else { INK }))
        .border_1()
        .border_color(color(if primary { TEAL } else { LINE }))
        .hover(move |style| style.bg(color(if primary { (0x005143, 0x68c8a9) } else { TINT })))
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            click(this);
            cx.notify()
        }))
}

fn message(name: &str, text: &str, user: bool) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .flex_shrink_0()
        .rounded_lg()
        .p_4()
        .bg(color(if user {
            (0xebf3ef, 0x20372d)
        } else {
            BACKGROUND
        }))
        .child(
            div()
                .text_xs()
                .text_color(color(TEAL))
                .child(name.to_owned()),
        )
        .child(div().line_height(px(24.)).child(text.to_owned()))
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(window.viewport_size().width);
        let split = self.side.is_some() && width >= 790.;
        let side_only = self.side.is_some() && !split;
        let side_width = if split {
            (width * 0.44).min(510.)
        } else if side_only {
            width
        } else {
            0.
        };
        let narrow = width - side_width < 740.;
        let sidebar = !side_only && (!narrow || self.menu);
        let private = self.private.as_ref();
        let chat = private.map_or(&self.chat, |p| &p.session.chat);
        let agent = chat.agent.as_ref();
        let id = private
            .map(|p| p.owner.as_str())
            .or_else(|| agent.map(|a| a.id.as_str()))
            .unwrap_or("");
        let archived = chat.archived;
        let writable = self.chat.can_write() && agent.is_some_and(|a| a.role == "main");
        let reply = chat
            .open_questions()
            .find(|q| Some(&q.id) == self.replying.as_ref());
        let queue = !narrow && reply.is_none() && agent.is_some_and(|a| a.status == "running");
        let mut title = agent
            .map(|item| item.display_name(tr))
            .unwrap_or_else(|| tr("Unterhaltungen").into());
        if private.is_some() {
            title = tr("Privater Chat").into();
        }
        if !chat.workspace_name.is_empty() {
            title = format!("{}  /  {title}", chat.workspace_name);
        }
        let mut header = div()
            .flex()
            .items_center()
            .h(px(68.))
            .flex_shrink_0()
            .gap_3()
            .px_4()
            .bg(color(SURFACE))
            .border_b_1()
            .border_color(color(LINE));
        if narrow {
            header = header.child(button(tr("Menü"), false, cx, |this| {
                this.menu = !this.menu
            }));
        }
        let main = &chat.conversation_models["main"];
        let (kind, model, vpn) = if let Some(p) = private {
            (
                p.session.provider_kind.as_str(),
                p.session.model.as_str(),
                true,
            )
        } else {
            (
                forms::text(main, "providerKind"),
                forms::text(main, "modelId"),
                agent.is_some_and(|a| a.require_vpn),
            )
        };
        let (security, security_tone) = models::trust(kind);
        let caption = format!(
            "{}{} · {}",
            if vpn { "VPN · " } else { "" },
            security,
            model
        );
        header = header.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(
                    div()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_lg()
                        .child(title),
                )
                .when(!model.is_empty(), |d| {
                    d.child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_xs()
                            .text_color(color(security_tone))
                            .child(caption),
                    )
                }),
        );
        if let Some(a) = agent {
            let action = match a.status.as_str() {
                "running" | "waiting" => Some((tr("Stoppen"), STOP)),
                "stopped" | "error" | "interrupted" => Some((tr("Fortsetzen"), RESUME)),
                _ => None,
            };
            if let Some((label, query)) = action.filter(|_| writable) {
                let args = json!({"agentId":id});
                header = header.child(button(label, false, cx, move |this| {
                    this.request(query, args.clone())
                }));
            }
        }
        if let Some(p) = private {
            if p.session.busy {
                header = header.child(button(tr("Stoppen"), false, cx, Self::stop_private));
            }
            header = header.child(button(
                if narrow {
                    tr("Löschen")
                } else {
                    tr("Jetzt löschen")
                },
                false,
                cx,
                Self::end_private,
            ));
        } else {
            header = header.child(button(
                if self.actions {
                    tr("Schließen")
                } else {
                    tr("Mehr")
                },
                false,
                cx,
                |this| this.actions = !this.actions,
            ));
        }
        let mut area = div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .min_w_0()
            .child(header)
            .when(self.actions, |d| d.child(self.toolbar(cx)));
        if (private.is_none() && self.offline) || self.error.is_some() {
            area = area.child(div().bg(color((0xffeed9, 0x583f25))).px_5().py_3().child(
                if self.offline && private.is_none() {
                    tr("Verbindung unterbrochen. Neuer Versuch läuft …").into()
                } else {
                    self.error.clone().unwrap_or_default()
                },
            ));
        }
        if let Some(goal) = &chat.goal {
            area = area.child(
                div()
                    .id("goal")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, _| this.status()))
                    .px_5()
                    .py_3()
                    .bg(color(TINT))
                    .text_sm()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(format!(
                        "{} · {}   {}",
                        tr("Ziel"),
                        goals::label(goal, chat),
                        goal.objective
                    )),
            );
        }
        let mut history = div()
            .id("transcript")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(if narrow { px(8.) } else { px(32.) })
            .py_4()
            .gap_2();
        let live = self.live.visible(chat);
        if let Some(p) = private {
            let info = if p.session.model.is_empty() {
                tr("Verbindung wird aufgebaut …").to_owned()
            } else {
                format!(
                    "{} · {} {}\n{}",
                    p.session.model,
                    tr("Suche"),
                    if p.session.search == "off" {
                        tr("aus")
                    } else {
                        p.session.search.as_str()
                    },
                    tr(
                        "Verlauf und Dateien werden beim Schließen, bei Verbindungsverlust oder nach 30 Minuten Inaktivität verworfen. Modell- und Suchanbieter können übermittelte Daten verarbeiten."
                    )
                )
            };
            history = history.child(
                div()
                    .flex_shrink_0()
                    .p_3()
                    .text_sm()
                    .text_color(color(MUTED))
                    .child(info),
            );
        } else if chat.messages.is_empty() && live.is_none() {
            let welcome = self.route == Route::Home;
            let info = if welcome {
                tr("Wähle eine Unterhaltung oder beginne eine neue.")
            } else if writable {
                tr("Schreibe die erste Nachricht.")
            } else if archived {
                tr("Diese Unterhaltung ist archiviert.")
            } else if agent.is_some() {
                tr("Diese Unterhaltung ist schreibgeschützt.")
            } else {
                tr("Unterhaltung wird geladen …")
            };
            history = history.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .gap_4()
                    .child(div().text_2xl().child(if welcome {
                        tr("Womit möchtest du anfangen?")
                    } else {
                        "Zentrale"
                    }))
                    .child(div().text_color(color(MUTED)).child(info))
                    .when(welcome, |d| {
                        d.child(button(tr("Neue Unterhaltung"), true, cx, Self::new_chat))
                    }),
            );
        }
        if let Some(a) = agent.filter(|a| !a.task_sources.is_empty()) {
            let sources = a.task_sources.clone();
            history = history.child(button(
                tr("GitHub-Quelle · Externer Kontext"),
                false,
                cx,
                move |_| create::sources(&sources),
            ));
        }
        if chat.more {
            history = history.child(button(
                if self.loading_page {
                    tr("Wird geladen …")
                } else {
                    tr("Ältere Nachrichten")
                },
                false,
                cx,
                Self::older,
            ));
        }
        let branchable =
            writable && !agent.is_some_and(|a| matches!(a.status.as_str(), "running" | "waiting"));
        let reviewer = agent.is_some_and(|a| a.role == "approver");
        if reviewer {
            history = history.child(button(
                tr("Freigabeprüfungen ansehen"),
                true,
                cx,
                Self::review_history,
            ));
        }
        for m in chat.messages.iter().rev().filter(|_| !reviewer) {
            let mut row = div()
                .id(SharedString::from(m.id.clone()))
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_1()
                .min_w_0();
            match m.role.as_str() {
                "user" => {
                    row = row.child(message(tr("Du"), &m.content, true));
                    if let Some(delivery) = &m.delivery {
                        if let Some((name, _)) = &delivery.file {
                            row = row.child(format!("{} · {name}", tr("Anhang")));
                        }
                        match delivery.status {
                            "pending" => row = row.child(tr("Wird gesendet …")),
                            "rejected" => {
                                row = row.child(tr("Die Nachricht konnte nicht gesendet werden."))
                            }
                            _ => {}
                        }
                    }
                }
                "assistant" if !m.content.is_empty() => {
                    let blocks = m.formatted.get_or_init(|| {
                        crate::markdown::parse_links(&m.content, |href| {
                            let a = agent
                                .filter(|_| writable && !m.streaming && self.private.is_none())?;
                            crate::workspace_link::link(href, &a.project_id, &a.id)
                        })
                    });
                    row = row.child(response::answer(
                        blocks,
                        (!m.streaming).then_some(m.content.as_str()),
                    ))
                }
                "goal" => {
                    if let Ok(goal) = serde_json::from_str::<Goal>(&m.content) {
                        row = row.child(message(
                            &format!("{} · {}", tr("Ziel"), goals::status(&goal.status)),
                            &goals::summary(&goal),
                            false,
                        ));
                    }
                }
                _ => {}
            }
            if m.role == "tool"
                || !m.activities.is_empty()
                || !m.changes.is_empty()
                || m.change.is_some()
            {
                let key = m.id.clone();
                let label = m
                    .tool_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|name| {
                        zentrale_transcript::activity::View::default()
                            .tool_label(name, &Value::Null)
                    })
                    .unwrap_or_else(|| tr("Aktivitäten und Änderungen").into());
                row = row.child(button(format!("›  {label}"), false, cx, move |this| {
                    this.details(Some(&key))
                }));
            }
            for file in &m.attachments {
                let (owner, key, name) = (id.to_owned(), file.id.clone(), file.name.clone());
                let mut actions = div()
                    .id(SharedString::from(key.clone()))
                    .flex()
                    .flex_wrap()
                    .gap_2();
                if let Some(kind) = file.preview(private.is_some()) {
                    let (owner, key, name) = (owner.clone(), key.clone(), name.clone());
                    actions = actions.child(button(tr("Ansehen"), false, cx, move |this| {
                        this.preview_file(&owner, &key, &name, kind)
                    }));
                }
                row = row.child(actions.child(button(
                    format!("Download · {}", file.name),
                    false,
                    cx,
                    move |this| {
                        if let Some(p) = &this.private {
                            if p.owner == owner {
                                p.save(&key, &name)
                            }
                        } else {
                            download(&owner, &key)
                        }
                    },
                )));
            }
            if branchable && m.role == "user" {
                let (fork, edit) = (m.id.clone(), m.id.clone());
                row = row.child(
                    div()
                        .flex()
                        .gap_2()
                        .justify_end()
                        .child(button(tr("Abzweigen"), false, cx, move |this| {
                            this.branch(&fork, false)
                        }))
                        .child(button(tr("Bearbeiten"), false, cx, move |this| {
                            this.branch(&edit, true)
                        })),
                );
            }
            history = history.child(row);
        }
        if let Some(frame) = live {
            history = history.child(
                div()
                    .id("stream")
                    .flex_shrink_0()
                    .child(response::answer(&crate::markdown::parse(&frame.text), None)),
            );
        }
        if let Some(e) = agent
            .and_then(|a| a.error.as_ref())
            .filter(|s| !s.is_empty())
        {
            history = history.child(
                div()
                    .px_4()
                    .text_color(color((0xad402b, 0xffac99)))
                    .child(e.clone()),
            );
        }
        if writable {
            for input in chat.agent_inputs.iter().filter(|i| i.waiting()) {
                let args = json!({"agentId":id, "id":input.id});
                history = history.child(
                    div()
                        .id(SharedString::from(input.id.clone()))
                        .flex()
                        .gap_2()
                        .items_center()
                        .p_2()
                        .bg(color(TINT))
                        .flex_shrink_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(format!("{} · {}", tr("Wartet"), input.label())),
                        )
                        .child(button(tr("Entfernen"), false, cx, move |this| {
                            this.request(CANCEL, args.clone())
                        })),
                );
            }
            for item in self.outbox.items().iter().filter(|i| i.agent_id == id) {
                let state = match item.status {
                    Status::Sending => tr("Wird gesendet …"),
                    Status::Unconfirmed => {
                        tr("Übernahme noch nicht bestätigt. Wird erneut versucht.")
                    }
                    Status::Accepted => tr("Vom Server übernommen"),
                    Status::Failed => tr("Noch nicht übernommen"),
                };
                let receipt = item.id.clone();
                let message = if item.error.is_empty() {
                    state.to_string()
                } else {
                    format!("{state} · {}", item.error)
                };
                let mut row = div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .p_2()
                    .bg(color(TINT))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(format!("{message} · {}", item.text)),
                    );
                if item.retryable() {
                    row = row.child(button(
                        tr("Nachricht erneut senden"),
                        false,
                        cx,
                        move |this| this.outbox.retry(&receipt),
                    ));
                }
                history = history.child(row);
            }
            for question in chat.open_questions() {
                history = history.child(self.question(question, cx));
            }
        }
        area = area.child(history);
        let wide_sidebar = if sidebar { SIDE } else { 0. };
        let editable = writable || private.is_some_and(|p| !p.session.model.is_empty());
        let show_editor = editable && !side_only && !(narrow && sidebar);
        let allow_file = reply.is_none() && private.is_none_or(|p| p.session.vm);
        let target = reply.map(|q| format!("answer/{}", q.id));
        self.web.editor(
            if editable {
                target.as_deref().unwrap_or(id)
            } else {
                ""
            },
            wide_sidebar
                + if !allow_file {
                    22.
                } else if narrow {
                    76.
                } else {
                    122.
                },
            side_width + if queue { 226. } else { 118. },
            show_editor,
            private.is_some_and(|p| p.locked()),
        );
        if show_editor {
            if !self.command.is_empty() && reply.is_none() {
                area = area.child(self.commands(cx));
            }
            if let Some(files) = private
                .map(|p| &p.uploads)
                .or_else(|| self.uploads.get(id))
                .filter(|files| !files.is_empty() && reply.is_none())
            {
                let mut tray = div()
                    .id("files")
                    .max_h(px(134.))
                    .flex_shrink_0()
                    .mx_4()
                    .overflow_y_scroll();
                for file in files {
                    let (owner, file_id) = (id.to_owned(), file.id.clone());
                    tray = tray.child(
                        div()
                            .id(SharedString::from(file_id.clone()))
                            .flex()
                            .items_center()
                            .gap_2()
                            .py_1()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(file.file.name()),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(color(MUTED))
                                    .child(file.size_label()),
                            )
                            .children(self.draft_preview(file, cx))
                            .child(button(tr("Entfernen"), false, cx, move |this| {
                                if let Some(p) = &mut this.private {
                                    if owner == p.owner && !p.locked() {
                                        p.uploads.retain(|file| file.id != file_id);
                                    }
                                } else if this.pending.is_none()
                                    && let Some(files) = this.uploads.get_mut(&owner)
                                {
                                    files.retain(|file| file.id != file_id);
                                    this.error = None;
                                }
                            })),
                    );
                }
                area = area.child(tray);
            }
            let phase = chat
                .agent_run_state
                .as_ref()
                .map(|r| r.phase.as_str())
                .unwrap_or("");
            let status = match phase {
                "retrying_turn" => tr("Unterbrochen · neuer Versuch folgt automatisch"),
                "waiting_pool" => tr("Wartet auf einen freien Rechner"),
                _ if private.is_some_and(|p| p.session.busy)
                    || agent.is_some_and(|a| a.status == "running") =>
                {
                    tr("Zentrale arbeitet …")
                }
                _ => "",
            };
            let hint = div().mx_4().py_1().text_sm().text_color(color(MUTED));
            let hint = if let Some(q) = reply {
                hint.flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(q.title.clone()),
                    )
                    .child(button(tr("Zur Nachricht"), false, cx, |this| {
                        this.replying = None
                    }))
            } else {
                hint.child(status)
            };
            area = area.child(hint).child(
                div()
                    .h(px(74.))
                    .mx_4()
                    .mb_4()
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .items_center()
                    .bg(color(SURFACE))
                    .border_1()
                    .border_color(color(LINE))
                    .rounded_lg()
                    .px_3()
                    .gap_2()
                    .when(allow_file, |d| {
                        d.child(button(
                            if narrow { "+" } else { tr("+ Datei") },
                            false,
                            cx,
                            |this| {
                                if this.pending.is_none() {
                                    this.web.pick_files();
                                }
                            },
                        ))
                    })
                    .child(div().flex_1())
                    .when(queue, |d| {
                        d.child(button(tr("Einreihen"), false, cx, |this| {
                            this.compose(true)
                        }))
                    })
                    .child(button(
                        if self.pending.is_some() {
                            "…"
                        } else {
                            tr("Senden")
                        },
                        true,
                        cx,
                        |this| this.compose(false),
                    )),
            );
        }
        div()
            .size_full()
            .flex()
            .font_family("Ubuntu")
            .text_size(px(15.))
            .text_color(color(INK))
            .bg(color(BACKGROUND))
            .when(sidebar, |root| root.child(self.sidebar(cx)))
            .when(!side_only && narrow && self.menu, |root| {
                root.child(
                    div()
                        .p_3()
                        .child(button(tr("Zurück"), false, cx, |this| this.menu = false)),
                )
            })
            .when(!(side_only || narrow && self.menu), |root| root.child(area))
            .when(self.side.is_some(), |root| {
                root.child(self.side_panel(side_width, cx))
            })
    }
}

// The classic shell hosts the same dialog until its remaining pages move.
#[wasm_bindgen]
pub fn open_panel(mode: &str, data: &str, send: web_sys::js_sys::Function) -> Result<(), JsValue> {
    let value: Value = serde_json::from_str(data).map_err(|_| "Invalid dialog data")?;
    forms::mount();
    crate::watch::connect(move |frame| {
        let _ = send.call1(&JsValue::NULL, &frame.to_string().into());
    });
    dialog(mode, value)
}

fn dialog(mode: &str, value: Value) -> Result<(), JsValue> {
    match mode {
        "palette" => palette::open(value, true, |key| forms::panel().set_return_value(&key)),
        "provider" => providers::open(
            forms::text(&value, "owner"),
            &value["initial"],
            forms::text(&value, "action"),
        ),
        "review" => review::open(
            forms::text(&value, "agentId"),
            value["write"] == true,
            value["comment"] == true,
            true,
        ),
        "authenticate" => forms::account::authenticate(value["setup"] == true, |_| {}),
        "key" => keys::edit(
            forms::text(&value, "action"),
            value["personal"] == true,
            &value["key"],
        ),
        "pool" => machines::pool(forms::text(&value, "id"), value["personal"] == true),
        "machine" => machines::configure(forms::text(&value, "owner"), forms::text(&value, "id")),
        "agent-ssh" => commands::agent_keys(forms::text(&value, "agentId")),
        "identity" => forms::account::edit_identity(forms::account::identity_form(&value)),
        "rename" => actions::rename(forms::text(&value, "id"), forms::text(&value, "name")),
        "metadata" => models::metadata(&value),
        "model-releases" | "model-defaults" => models::releases::open(mode == "model-defaults"),
        "create" => create::open(value["workspaceId"].clone(), true),
        "model-choice" => models::choose(value),
        "workspace" | "source" | "connect-source" | "move" => legacy::open(mode, value),
        "git-disconnect" => Form::new(
            tr("Git-Verbindung trennen?"),
            tr("Trennen"),
            "mutation($id:String!){disconnectGitConnection(connectionId:$id)}",
            json!({"id":value["id"]}),
        )
        .note(&git::label(&value))
        .save(),
        "git-connect" | "git-configure" => git::connect(value, mode == "git-configure"),
        "share" => sharing::members(forms::text(&value, "agentId").into()),
        "archive" => sharing::archive(
            forms::text(&value, "id"),
            forms::text(&value, "name"),
            value["archivePending"] == true,
        ),
        "user" => forms::load("{status{oidc}}", json!({}), move |data| {
            settings::account(value, data["status"]["oidc"] == true)
        }),
        "grants" => settings::grants(value),
        "retention" => settings::short_chat_settings(),
        "prompt" => settings::system_prompt(),
        "knowledge" => settings::documents(0),
        "memory" => settings::memory(),
        "vpn" => settings::vpn(),
        "mail" => settings::mail(),
        "shares" => settings::shares(),
        "conversation" => models::conversation(
            forms::text(&value, "agentId"),
            forms::text(&value, "projectId"),
            "main",
        ),
        "hf-token" => huggingface::open("token"),
        "hf-oauth" => huggingface::open("oauth"),
        "hf-configure" => huggingface::open("configure"),
        "hf-disconnect" => huggingface::disconnect(),
        "humanizer" => models::humanizer(),
        "web" => settings::web_search(),
        "private" => models::private_settings(),
        _ => return Err("Unknown dialog".into()),
    }
    Ok(())
}

#[wasm_bindgen]
pub async fn start() {
    crate::appearance::current().apply();
    forms::mount();
    // Preserve bookmarks for screens that still use the original client.
    let hash = location();
    if let Some(target) = Editor::parse(&hash) {
        if let Some(account) = forms::account().await {
            editor::launch(target, account);
        }
        return;
    }
    if hash.starts_with("#/editor/") {
        let _ = crate::browser::window().location().replace("/app/");
        return;
    }
    if hash.starts_with("#/")
        && !matches!(hash.as_str(), "#/" | "#/chats")
        && Route::parse(&hash) == Route::Home
    {
        let _ = web_sys::window()
            .unwrap()
            .location()
            .replace(&format!("/classic/{hash}"));
        return;
    }
    let Some(account) = forms::account().await else {
        return;
    };
    gpui_platform::web_init();
    gpui_platform::single_threaded_web().run(move |cx: &mut App| {
        cx.text_system()
            .add_fonts(vec![
                Cow::Borrowed(include_bytes!("../Ubuntu-Regular.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../Ubuntu-Bold.ttf").as_slice()),
                Cow::Borrowed(include_bytes!("../JetBrainsMono.ttf").as_slice()),
            ])
            .expect("embedded fonts");
        cx.open_window(Default::default(), move |_, cx| {
            cx.new(|cx| {
                let entity = cx.weak_entity();
                let app = cx.to_async();
                let mut workspace = Workspace {
                    account,
                    ..Default::default()
                };
                workspace.web.connect(
                    workspace.account["id"].as_str().unwrap_or_default(),
                    Rc::new(move |event| {
                        let _ = entity.update(&mut app.clone(), |this: &mut Workspace, cx| {
                            if let Err(e) = this.receive(event) {
                                this.error = Some(e.to_string())
                            }
                            cx.notify();
                        });
                    }),
                );
                let notify = workspace.web.notify.clone().unwrap();
                workspace.outbox = Outbox::open(
                    workspace.account["id"].as_str().unwrap_or_default(),
                    move |event| {
                        let notify = notify.clone();
                        wasm_bindgen_futures::spawn_local(
                            async move { notify(Event::Delivery(event)) },
                        );
                    },
                );
                workspace
            })
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
