use crate::browser::label as tr;
mod actions;
mod ui;
use gpui_kit::component::{
    Disableable as _, Selectable as _, Sizable as _,
    alert::Alert,
    button::ButtonVariants as _,
    empty::{Empty, EmptyDescription, EmptyHeader},
    message::MessageContent,
};
use ui::*;
pub(crate) use ui::{
    explained_label, settings_list_row, settings_row_actions, settings_row_description,
};
mod activity;
mod catalog;
mod commands;
mod composer;
mod create;
pub(crate) mod dialogs;
mod diff;
mod export;
mod files;
mod git;
mod goals;
mod history;
mod machines;
mod menu;
mod models;
pub(crate) mod palette;
pub(super) mod private_chat;
mod provider_icons;
mod providers;
mod report;
pub(crate) mod response;
mod settings;
mod sharing;
mod side;
mod tikz;
use crate::appearance::{
    ACCENT, BACKGROUND, CODE, HOVER, INK, LINE, MUTED, NAVIGATION, SURFACE, TINT, Tone, kit_button,
};
use crate::browser::{Browser, Event, Upload, download, location, navigate, receipt_id};
use crate::conversation::*;
use crate::forms::{self, Form};
use gpui_kit::{App, Context, ScrollHandle, SharedString, Window, div, prelude::*, px};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use zentrale_engine::attachments::{self, Limit};
use zentrale_engine::network::Network;

const INDEX: &str = "sidebar";
pub const OLDER: &str = "recentMessages";
const CHAT: &str = "conversation";
const CANCEL: &str = "cancelInput";
const ANSWER: &str = "answerQuestion";
use crate::outbox::{Outbox, Status, Update};
const STOP: &str = "stopAgent";
const RESUME: &str = "resumeInputs";

pub(crate) fn color(tone: Tone) -> gpui_kit::Rgba {
    gpui_kit::rgb(crate::appearance::current().color(tone))
}
const SIDE: f32 = 256.;
const HOME_DRAFT: &str = "draft/home";

#[derive(Default)]
struct Workspace {
    account: Value,
    archive: Option<export::Viewer>,
    route: Route,
    index: Index,
    chat: Conversation,
    visit: Option<goals::Visit>,
    side: Option<side::SideChat>,
    side_source: Option<(String, String)>,
    command_after_continue: Option<(String, String, String)>,
    side_scroll: ScrollHandle,
    private: Option<private_chat::PrivateChat>,
    private_draft: Option<private_chat::Draft>,
    replying: Option<String>,
    live: Streams,
    error: Option<String>,
    offline: bool,
    retry_tick: std::cell::Cell<bool>,
    pending: Option<Value>,
    outbox: Outbox,
    uploads: HashMap<String, Vec<Upload>>,
    web: Browser,
    generation: u64,
    menu: bool,
    actions_open: bool,
    history: history::Pager,
    settings_route: Option<settings::SettingsRoute>,
    preferences: settings::Preferences,
    home_model: Value,
    home_network: Network,
    home_target: Option<String>,
    command: commands::SlashMenu,
    scroll: ScrollHandle,
    activities: activity::Expansions,
}

fn diagnostic(message: &str) -> &str {
    if crate::appearance::current().english {
        crate::translation::lookup(message).unwrap_or(message)
    } else {
        crate::translation::german_error(message)
    }
}

impl Workspace {
    fn retry_label(&self, retry: &zentrale_engine::receipt::ModelRetry) -> String {
        let remaining = retry
            .retry_at_millis
            .saturating_sub(web_sys::js_sys::Date::now() as u64);
        let seconds = remaining.div_ceil(1000);
        let label = if seconds == 0 || seconds > u64::from(retry.delay_seconds) {
            // A skewed client clock cannot provide an accurate countdown.
            crate::translation::fill(
                tr("Versuch {} von {} nach {} s Pause"),
                &[&retry.attempt, &retry.max_attempts, &retry.delay_seconds],
            )
        } else {
            if let Some(notify) = self.web.notify.clone()
                && !self.retry_tick.replace(true)
            {
                let tick = Closure::once_into_js(move || notify(Event::RetryTick));
                if crate::browser::window()
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        tick.unchecked_ref(),
                        ((remaining - 1) % 1000 + 1) as i32,
                    )
                    .is_err()
                {
                    self.retry_tick.set(false);
                }
            }
            crate::translation::fill(
                tr("Versuch {} von {} in {} s"),
                &[&retry.attempt, &retry.max_attempts, &seconds],
            )
        };
        format!("{} · {label}", diagnostic(&retry.reason))
    }

    fn message_rows(
        &self,
        mut history: gpui_kit::Stateful<gpui_kit::Div>,
        id: &str,
        messages: &[Message],
        branchable: bool,
        layout: Option<&history::Layout>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let mut tool_rows = Vec::new();
        for (m, duration) in crate::conversation::timed_messages(messages) {
            let mut files = self.message_attachments(id, m, cx);
            let mut row = div()
                .id(SharedString::from(m.id.clone()))
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_1()
                .min_w_0()
                .children(layout.and_then(|layout| layout.marker(&m.id)));
            match m.role.as_str() {
                "user" => {
                    let body = MessageContent::new().gap_1().children(files.take());
                    let prompt = message_with_content(tr("Du"), &m.content, true, body);
                    row = row.child(prompt.when(branchable || !m.content.is_empty(), |prompt| {
                        prompt.footer(message_actions(&m.content).when(branchable, |footer| {
                            let (fork, edit) = (m.id.clone(), m.id.clone());
                            footer
                                .child(message_action(
                                    tr("Abzweigen"),
                                    Glyph::GitFork,
                                    cx,
                                    move |this| this.branch(&fork, false),
                                ))
                                .child(message_action(
                                    tr("Bearbeiten"),
                                    Glyph::Pencil,
                                    cx,
                                    move |this| this.branch(&edit, true),
                                ))
                        }))
                    }));
                    if let Some(delivery) = &m.delivery {
                        let label = match delivery.status {
                            "pending" => Some(tr("Wird gesendet …")),
                            "rejected" => Some(tr("Die Nachricht konnte nicht gesendet werden.")),
                            _ => None,
                        };
                        if let Some(label) = label {
                            row = row.child(
                                div()
                                    .self_end()
                                    .text_sm()
                                    .text_color(color(MUTED))
                                    .child(label),
                            );
                        }
                    }
                }
                "assistant" if !m.content.is_empty() => {
                    let blocks = m.formatted.get_or_init(|| {
                        crate::markdown::parse_answer_links(&m.content, |url| {
                            export::has_attachment(url).then(|| url.to_owned())
                        })
                    });
                    row = row.child(response::answer(
                        &m.model_name,
                        &m.provider_brand,
                        blocks,
                        (!m.streaming).then_some(m.content.as_str()),
                        duration,
                    ))
                }
                "goal" => {
                    if let Ok(goal) = serde_json::from_str::<Goal>(&m.content) {
                        row = row.child(message(
                            &format!("{}, {}", tr("Ziel"), goals::status(&goal.status)),
                            &goals::summary(&goal),
                            false,
                        ));
                    }
                }
                _ => {}
            }
            if activity::has_details(m) {
                row = row.child(self.inline_activity(m, cx));
            }
            row = row.children(files);
            if m.role == "tool" && m.attachments.is_empty() {
                tool_rows.push(row);
            } else {
                history = history
                    .children(activity::take_rows(&mut tool_rows))
                    .child(row);
            }
        }
        history.children(activity::take_rows(&mut tool_rows))
    }

    fn receive(&mut self, event: Event) -> Result<(), Box<dyn std::error::Error>> {
        match event {
            Event::SettingsLoaded(request, key, result) => {
                self.preferences.receive(request, key, result)
            }
            Event::SettingsFormClosed => {
                if let Some(route) = self.settings_route {
                    self.settings_form_closed(route);
                }
            }
            Event::PrivateDefault(owner, model) => {
                if let Some(draft) = &mut self.private_draft
                    && draft.owner == owner
                    && draft.model.is_null()
                {
                    draft.model = model;
                }
            }
            Event::Private(owner, action) => self.private_event(owner, action)?,
            Event::Command(prefix) => self.command.set(&prefix),
            Event::CancelCommand => {
                let (owner, draft) = self.web.draft();
                if crate::composer::slash_prefix(&draft).is_some() {
                    let owner = owner.to_owned();
                    self.web.clear(&owner, &draft);
                    self.command.clear();
                    self.error = None;
                }
            }
            Event::RetryTick => self.retry_tick.set(false),
            Event::DraftChanged => {}
            Event::HomeModel(model) => {
                if let Some(draft) = &mut self.private_draft {
                    draft.model = model;
                } else {
                    self.home_model = model;
                }
            }
            Event::HomeTarget(target) => {
                if let Some(draft) = &mut self.private_draft {
                    draft.target = target;
                } else {
                    self.home_target = target;
                }
            }
            Event::Palette => self.directory(),
            Event::QuickAction(key) => self.quick_action(&key),
            Event::Side => {
                if self.side_scroll.max_offset().y + self.side_scroll.offset().y < px(40.) {
                    self.side_scroll.scroll_to_bottom();
                }
            }
            Event::SideInput(true) => self.send_side(),
            Event::SideInput(false) => self.close_side(),
            Event::SideSource(id, initial) => {
                self.select_chat(&Route::Chat(id.clone()).path());
                self.side_source = Some((id, initial));
            }
            Event::Route => {
                let hash = location();
                if let Some(route) =
                    settings::SettingsRoute::parse(&hash, self.account["role"] == "admin")
                {
                    let path = route.path();
                    if hash != path {
                        crate::browser::window()
                            .location()
                            .replace(&path)
                            .map_err(|_| tr("Ungültiger Link"))?;
                    } else if self.settings_route != Some(route) {
                        self.enter_settings(route);
                    }
                    return Ok(());
                }
                let route = Route::parse(&hash);
                if self.settings_route.take().is_some() {
                    forms::abandon();
                    dialogs::dismiss();
                    self.preferences.clear();
                    if self.route == route {
                        self.watch();
                        return Ok(());
                    }
                }
                self.close_side();
                forms::abandon();
                dialogs::dismiss();
                crate::terminal::close();
                self.command.clear();
                self.end_private();
                self.discard_private_draft();
                self.web
                    .send(json!({"type":"unsubscribe","requestId":self.generation.to_string()}));
                self.generation += 1;
                self.route = route;
                if self.command_after_continue.as_ref().is_some_and(
                    |(id, _, _)| !matches!(&self.route, Route::Chat(active) if active == id),
                ) {
                    self.command_after_continue = None;
                }
                if self.side_source.as_ref().is_some_and(
                    |(id, _)| !matches!(&self.route, Route::Chat(active) if active == id),
                ) {
                    self.side_source = None;
                }
                self.home_model = Value::Null;
                self.home_network = Network::Direct;
                self.home_target = None;
                self.chat = Conversation::default();
                self.live = Streams::default();
                self.visit = None;
                self.replying = None;
                self.error = None;
                self.menu = false;
                self.actions_open = false;
                self.history = history::Pager::default();
                self.scroll = ScrollHandle::default();
                self.watch();
            }
            Event::Connected => {
                self.offline = false;
                self.history.failed = false;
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
                                self.side_source = None;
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
                        let receipts = || {
                            chat.agent_inputs.iter().map(|m| m.id.clone()).chain(
                                chat.messages
                                    .iter()
                                    .filter(|m| m.role == "user")
                                    .map(|m| m.id.clone()),
                            )
                        };
                        if let Some(agent) = &chat.agent
                            && valid_id(&agent.id)
                            && self.route != Route::Chat(agent.id.clone())
                        {
                            if self.private.is_some()
                                || self.private_draft.is_some()
                                || self.settings_route.is_some()
                            {
                                return Ok(());
                            }
                            if let Route::Chat(source) = &self.route {
                                self.outbox.acknowledge(source, receipts());
                                let (owner, draft) = self.web.draft();
                                let moving_draft = self
                                    .pending
                                    .as_ref()
                                    .is_none_or(|pending| pending["afterContinue"].is_string());
                                if moving_draft && owner == source {
                                    self.web.move_draft(source, &agent.id, &draft);
                                    if let Some(files) = self.uploads.remove(source) {
                                        self.uploads
                                            .entry(agent.id.clone())
                                            .or_default()
                                            .extend(files);
                                    }
                                }
                            }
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
                            self.outbox.acknowledge(&agent.id, receipts());
                        }
                        self.chat.replace_recent(chat);
                        self.refresh_status();
                        if opening {
                            self.review_history();
                        }
                        if !self.chat.can_write() {
                            self.close_side();
                        }
                        if let Some((id, initial)) = self.side_source.take()
                            && self.chat.agent.as_ref().is_some_and(|a| a.id == id)
                        {
                            self.open_side(initial);
                        }
                        self.run_continued_command();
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
            Event::LoadOlder(generation) if generation == self.generation => self.older(),
            Event::LoadOlder(_) => {}
            Event::Page(generation, before, result) => {
                if generation != self.generation {
                    return Ok(());
                }
                self.history.loading = false;
                self.history.failed = result.is_err();
                let page: Conversation = serde_json::from_value(result?)?;
                let added = !page.messages.is_empty();
                if self.chat.append_page(&before, page.messages) && added {
                    if self.private.is_none() {
                        self.history.preserve(before);
                    }
                    self.refresh_status();
                }
            }
            Event::DraftArrow(key) => {
                if self.replying.is_none() && !self.move_command(&key) {
                    let preview = Conversation::default();
                    let chat = self.private.as_ref().map_or(
                        if self.private_draft.is_some() {
                            &preview
                        } else {
                            &self.chat
                        },
                        |p| &p.session.chat,
                    );
                    let notify = self.web.notify.clone().unwrap();
                    self.web
                        .composer
                        .borrow()
                        .recall(key, chat, move || notify(Event::DraftChanged));
                }
            }
            Event::Submit(queue) => self.compose(queue),
            Event::Selected(owner, files) => {
                if self.pending.is_some() || files.is_empty() {
                    return Ok(());
                }
                let draft = if let Some(p) = &mut self.private {
                    if owner != p.owner || !p.session.uploads || p.locked() {
                        return Ok(());
                    }
                    if files.len() != 1 || !p.uploads.is_empty() {
                        return Err(tr("Eine Datei pro privater Nachricht möglich.").into());
                    }
                    &mut p.uploads
                } else if self
                    .private_draft
                    .as_ref()
                    .is_some_and(|draft| draft.owner == owner)
                {
                    let draft = self.uploads.entry(owner).or_default();
                    if draft.len() + files.len() != 1 {
                        return Err(tr("Eine Datei pro privater Nachricht möglich.").into());
                    }
                    draft
                } else if owner == HOME_DRAFT || valid_id(&owner) {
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
                if let (Some(id), Some(text)) = (
                    result["createConversation"]["id"].as_str(),
                    args["firstDraft"].as_str(),
                ) {
                    if let Some(files) = self.uploads.remove(HOME_DRAFT) {
                        self.uploads.insert(id.to_owned(), files);
                    }
                    self.web.move_draft(HOME_DRAFT, id, text);
                    if self.route == Route::Home
                        && self.private.is_none()
                        && self.settings_route.is_none()
                    {
                        navigate(&Route::Chat(id.into()).path());
                    }
                    self.send_draft(id.to_owned(), text.to_owned(), "steer")?;
                } else if let (Some(id), Some(command), Some(source)) = (
                    result["continueConversation"]["id"]
                        .as_str()
                        .filter(|id| valid_id(id)),
                    args["afterContinue"].as_str(),
                    args["id"].as_str(),
                ) && matches!(&self.route, Route::Chat(active) if active == source || active == id)
                    && self.private.is_none()
                    && self.private_draft.is_none()
                    && self.settings_route.is_none()
                {
                    self.command_after_continue = Some((
                        id.to_owned(),
                        command.to_owned(),
                        forms::text(&args, "sideQuestion").to_owned(),
                    ));
                    self.run_continued_command();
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
        if forms::inline() {
            return;
        }
        if self.run_command() {
            return;
        }
        if self.private.is_some() {
            self.send_private(false);
            return;
        }
        if self.private_draft.is_some() {
            self.submit_private_draft();
            return;
        }
        let (owner, text) = self.web.draft();
        if self.pending.is_some() || self.offline || owner.is_empty() {
            return;
        }
        if owner == HOME_DRAFT && self.route == Route::Home {
            if text.trim().is_empty() && !self.has_attachments(owner) {
                return;
            }
            if self.start_model().is_empty() {
                forms::command(|| self.choose_home_model());
                return;
            }
            self.create_chat(text);
            return;
        }
        if self.replying.is_none()
            && self.chat.can_write()
            && forms::text(&self.chat.conversation_models["main"], "modelId").is_empty()
        {
            forms::command(|| self.model("main"));
            return;
        }
        if let Some(id) = self.replying.clone() {
            if owner == format!("answer/{id}") && !text.trim().is_empty() {
                self.answer(&id, &text);
            }
            return;
        }
        if !(self.chat.can_write() || self.chat.can_continue())
            || self.chat.agent.as_ref().map(|a| a.id.as_str()) != Some(owner)
        {
            return;
        }
        let mode = if queue { "queue" } else { "steer" };
        if text.trim().is_empty() && !self.has_attachments(owner) {
            return;
        }
        if let Err(message) = self.send_draft(owner.to_owned(), text, mode) {
            self.error = Some(message);
        }
    }

    fn has_attachments(&self, owner: &str) -> bool {
        self.uploads
            .get(owner)
            .is_some_and(|files| !files.is_empty())
    }

    fn send_draft(&mut self, owner: String, text: String, mode: &str) -> Result<(), String> {
        self.error = None;
        let files = self.uploads.get(&owner).cloned().unwrap_or_default();
        if files.is_empty() {
            self.outbox.send(&owner, &text, mode, Vec::new())?;
            self.web.clear(&owner, &text);
            self.scroll.scroll_to_bottom();
        } else {
            self.pending = Some(json!({"agentId":owner,"text":text,"mode":mode}));
            self.web.prepare(
                owner,
                self.account["id"].as_str().unwrap_or_default().into(),
                files,
            );
        }
        Ok(())
    }

    fn older(&mut self) {
        if !self.history.loading
            && !self.history.failed
            && !self.offline
            && self.private.is_none()
            && self.chat.more
            && let (Some(agent), Some(oldest)) = (&self.chat.agent, self.chat.messages.last())
        {
            self.history.loading = true;
            self.web.older(self.generation, &agent.id, &oldest.id);
        }
    }

    fn account(&mut self) {
        forms::dismiss_command();
        self.end_private();
        self.discard_private_draft();
        let user = self.account["username"].as_str().unwrap_or("").to_owned();
        Form::new(&user, tr("Abmelden"), "logout", json!({}))
            .note(tr(
                "Die Sitzung wird in diesem Browser beendet. Ungesendete Entwürfe gehen verloren.",
            ))
            .show(forms::reload);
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

    fn start_model(&self) -> &str {
        if let Some(draft) = &self.private_draft {
            return forms::text(&draft.model, "modelId");
        }
        self.home_model["modelId"]
            .as_str()
            .unwrap_or_else(|| forms::text(&self.index.start, "model"))
    }

    fn home_choice(&self) -> Value {
        if let Some(draft) = &self.private_draft {
            return draft.model.clone();
        }
        if self.home_model.is_object() {
            return self.home_model.clone();
        }
        let start = &self.index.start;
        json!({"providerId":start["providerId"],"providerKind":start["providerKind"],
               "modelId":start["model"],"reasoningLevel":start["reasoningLevel"]})
    }

    fn choose_home_model(&mut self) {
        let notify = self.web.notify.clone().unwrap();
        let current = self.home_choice();
        forms::load(self.home_model_query(), json!({}), move |mut data| {
            if forms::rows(&data, "choices").is_empty() {
                return actions::inspect(
                    tr("Modell wählen"),
                    tr("Keine Modelle für diese Auswahl verfügbar."),
                );
            }
            data["choice"] = models::reference(&current);
            let form = Form::new(tr("Modell wählen"), tr("Übernehmen"), "", json!({}))
                .compact_picker(tr("Modelle suchen"));
            models::select_released(form, &data, None).show(move |mut args| {
                let mut choice = args["choice"].take();
                if let Some(selected) = forms::rows(&data, "choices").iter().find(|m| {
                    m["providerId"] == choice["providerId"] && m["modelId"] == choice["modelId"]
                }) {
                    choice["providerKind"] = selected["providerKind"].clone();
                }
                if zentrale_engine::models::same(&choice, &current)
                    && current["reasoningLevel"].is_string()
                {
                    choice["reasoningLevel"] = current["reasoningLevel"].clone();
                }
                notify(Event::HomeModel(choice));
            });
        });
    }

    fn home_model_query(&self) -> &'static str {
        if self.private_draft.is_some() {
            "privateTargets"
        } else {
            "releasedModels"
        }
    }

    fn create_chat(&mut self, draft: String) {
        if self.offline || self.private.is_some() || self.pending.is_some() {
            return;
        }
        self.pending = Some(json!({"firstDraft":draft}));
        self.error = None;
        let mut variables = json!({"choice":self.home_model,"network":self.home_network});
        if let Some(target) = &self.home_target {
            variables["target"] = json!(target);
        }
        self.web.mutate("createConversation", variables);
    }

    fn new_chat(&mut self) {
        self.select_chat(&Route::Home.path());
    }

    fn question(&self, question: &Question, cx: &mut Context<Self>) -> impl IntoElement {
        let id = question.id.clone();
        let mut card = div()
            .id(SharedString::from(id.clone()))
            .flex()
            .flex_col()
            .gap_2()
            .flex_shrink_0()
            .p_4()
            .rounded_lg()
            .bg(color(TINT))
            .child(div().text_sm().text_color(color(ACCENT)).child(
                if question.mode == "advisory" {
                    tr("Rückfrage. Arbeit läuft weiter")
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
        forms::dismiss_command();
        self.menu = false;
        self.end_private();
        self.discard_private_draft();
        navigate(path);
    }

    fn sidebar(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::{
            avatar::Avatar,
            sidebar::{Sidebar, SidebarGroup, SidebarMenu, SidebarMenuItem},
        };
        let mut sidebar = Sidebar::new("navigation")
            .collapsible(false)
            .when(narrow, |s| s.w_full())
            .when(!narrow, |s| s.w(px(SIDE)));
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
            let menu = SidebarMenu::new().children(rows.map(|item| {
                let route = Route::Chat(item.id.clone());
                let active = self.settings_route.is_none()
                    && self.private.is_none()
                    && self.private_draft.is_none()
                    && route == self.route;
                let path = route.path();
                let tone = match item.status.as_str() {
                    "running" | "waiting" => (0x138661, 0x70d7b3),
                    "error" => (0xbf4728, 0xffab90),
                    _ if active => ACCENT,
                    _ => MUTED,
                };
                SidebarMenuItem::new(item.display_name(tr))
                    .id(SharedString::from(path.clone()))
                    .active(active)
                    .cursor_pointer()
                    .icon(icon(
                        if pinned {
                            Glyph::Pin
                        } else {
                            Glyph::MessageSquare
                        },
                        16.,
                        tone,
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_chat(&path);
                        cx.notify()
                    }))
            }));
            sidebar = sidebar.child(SidebarGroup::new(label).child(menu));
        }
        let account = forms::text(&self.account, "username").to_owned();
        let head = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().min_w_0().child(nav(
                        tr("Neuer Chat"),
                        Glyph::Plus,
                        cx,
                        Self::new_chat,
                    )))
                    .when(narrow, |d| {
                        d.child(
                            control("close-navigation", cx, |this| this.menu = false)
                                .ghost()
                                .icon(Glyph::X)
                                .tooltip(tr("Schließen"))
                                .accessibility_label(tr("Schließen")),
                        )
                    }),
            )
            .child(
                nav(tr("Privater Chat"), Glyph::Lock, cx, Self::start_private)
                    .toggled(self.private.is_some() || self.private_draft.is_some())
                    .selected(self.private.is_some() || self.private_draft.is_some()),
            )
            .child(nav(tr("Suchen"), Glyph::Search, cx, Self::directory));
        let foot = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .pt_2()
            .border_t_1()
            .border_color(color(LINE))
            .child(
                nav(
                    tr("Einstellungen"),
                    Glyph::Settings,
                    cx,
                    Self::open_settings,
                )
                .selected(self.settings_route.is_some()),
            )
            .child(
                control("account", cx, Self::account)
                    .ghost()
                    .w_full()
                    .justify_start()
                    .accessibility_label(account.clone())
                    .child(Avatar::new().name(account.clone()).small())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(account),
                    )
                    .child(icon(Glyph::Ellipsis, 16., MUTED)),
            );
        sidebar.header(head).footer(foot)
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(window.viewport_size().width);
        let root = div()
            .size_full()
            .flex()
            .font_family(crate::appearance::FONT_FAMILY)
            .text_size(px(15.))
            .text_color(color(INK))
            .bg(color(BACKGROUND));
        if self.archive.is_some() {
            return root.child(self.render_archive(width, cx));
        }
        let modal_open = dialogs::sync(window, cx);
        if self.account.is_null() {
            let login = crate::browser::window()
                .document()
                .and_then(|doc| doc.body())
                .is_some_and(|body| body.class_list().contains("login"));
            return root.when(login, |root| {
                root.child(forms::login_view(
                    width,
                    f32::from(window.visual_viewport_bounds().size.height),
                ))
                .child(sign_in_preferences())
            });
        }
        if let Some(route) = self.settings_route {
            self.web.hide_editor();
            commands::announce_selection(None);
            self.web.transcript(&[], None);
            side::draft().set_hidden(true);
            return root.child(self.settings(route, width, window, cx));
        }
        let split = self.side.is_some() && width >= 790.;
        let side_only = self.side.is_some() && !split;
        if self.side.is_some() {
            side::draft().set_hidden(self.actions_open || modal_open);
        }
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
        let private_draft = self.private_draft.as_ref();
        let private_mode = private.is_some() || private_draft.is_some();
        let home = private_draft.is_some() || self.route == Route::Home && private.is_none();
        let wide_sidebar = if sidebar { SIDE } else { 0. };
        let gutter =
            ((width - wide_sidebar - side_width - 760.) * 0.5).max(if narrow { 12. } else { 32. });
        let preview = Conversation::default();
        let chat = private.map_or(
            if private_draft.is_some() {
                &preview
            } else {
                &self.chat
            },
            |p| &p.session.chat,
        );
        let agent = chat.agent.as_ref();
        let id = private
            .map(|p| p.owner.as_str())
            .or_else(|| agent.map(|a| a.id.as_str()))
            .unwrap_or("");
        self.activities.bind(id);
        let archived = chat.archived;
        let writable = self.chat.can_write() && agent.is_some_and(|a| a.role == "main");
        let continuing = private.is_none() && chat.can_continue();
        let reply = chat
            .open_questions()
            .find(|q| Some(&q.id) == self.replying.as_ref());
        let running = agent.is_some_and(|a| a.status == "running");
        let queue = !continuing && reply.is_none() && running;
        let private_busy = private.is_some_and(|p| p.session.busy);
        let disconnected =
            (home || writable) && !private_mode && self.index.start["connected"] == false;
        let editable = home || writable || continuing || private.is_some();
        let show_editor = editable && !disconnected && !side_only && !(narrow && sidebar);
        let inline = forms::inline();
        let editor_visible = show_editor && !self.actions_open && !modal_open && !inline;
        let editor_locked = private.is_some_and(|p| p.locked()) || (home && self.pending.is_some());
        let target = reply.map(|q| format!("answer/{}", q.id));
        let editor_owner = if home {
            private_draft.map_or(HOME_DRAFT, |draft| draft.owner.as_str())
        } else if editable {
            target.as_deref().unwrap_or(id)
        } else {
            ""
        };
        if self.web.editor(editor_owner, editor_visible, editor_locked) {
            self.command.clear();
            let (_, draft) = self.web.draft();
            self.command
                .set(crate::composer::slash_prefix(&draft).unwrap_or_default());
        }
        let commands = if editor_visible && !editor_locked && reply.is_none() {
            self.commands(gutter, cx)
        } else {
            commands::announce_selection(None);
            None
        };
        let frame = self.live.visible(chat);
        let live = frame.filter(|frame| !frame.text.is_empty());
        let thinking = private
            .map(|chat| chat.session.reasoning_preview.as_str())
            .or_else(|| frame.map(|frame| frame.thinking.as_str()))
            .filter(|text| !text.trim().is_empty());
        let reviewer = agent.is_some_and(|a| a.role == "approver");
        let starting_vm =
            running && agent.and_then(|a| a.error.as_deref()) == Some("MicroVM wird gestartet …");
        let phase = chat.agent_run_state.as_ref().map(|r| r.phase.as_str());
        let retrying = phase == Some("retrying_turn") && (running || private_busy);
        let retry = chat
            .agent_run_state
            .as_ref()
            .filter(|_| retrying)
            .and_then(|run| run.retry.as_ref())
            .map(|info| self.retry_label(info));
        let failed_private = private.and_then(|p| p.session.failed.as_ref());
        let retry_input = chat.retry_input();
        let error = agent
            .filter(|_| !starting_vm && !retrying)
            .and_then(|a| a.error.as_deref())
            .or_else(|| failed_private.map(|(_, reason)| reason.as_str()))
            .filter(|s| !s.is_empty())
            .or_else(|| retry_input.map(|_| "Antwort abgebrochen oder nicht verfügbar."))
            .map(diagnostic);
        let streaming = live.is_some()
            || chat
                .messages
                .iter()
                .any(|m| m.streaming && !m.content.is_empty());
        let progress = match phase {
            _ if reviewer => None,
            _ if self
                .pending
                .as_ref()
                .is_some_and(|pending| pending["afterContinue"].is_string()) =>
            {
                Some(tr("Unterhaltung wird fortgesetzt …"))
            }
            _ if starting_vm => Some(tr("MicroVM wird gestartet …")),
            Some("starting_vm") => Some(tr("MicroVM wird gestartet …")),
            _ if retrying => Some(tr("Wird erneut versucht …")),
            Some("waiting_pool") => Some(tr("Wartet auf einen freien Rechner")),
            _ if running || private_busy => Some(if thinking.is_some() && !streaming {
                tr("Denkt nach …")
            } else {
                tr("Arbeitet …")
            }),
            _ => None,
        };
        let empty = chat.messages.is_empty()
            && chat.agent_inputs.is_empty()
            && !self.outbox.items().iter().any(|item| item.agent_id == id)
            && live.is_none();
        let intro = (home || writable || private.is_some()) && empty;
        let bottom = if intro && !inline && commands.is_none() && self.error.is_none() {
            (f32::from(window.viewport_size().height) * 0.32 - 40.).max(20.)
        } else if narrow {
            12.
        } else {
            24.
        };
        let mut area = div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .min_w_0()
            .when(!home || narrow, |d| {
                d.child(self.chat_header(chat, narrow, writable, cx))
            });
        if (private.is_none() && self.offline) || self.error.is_some() {
            let alert = if self.offline && private.is_none() {
                Alert::warning(
                    "connection",
                    tr("Verbindung unterbrochen. Neuer Versuch läuft …"),
                )
            } else {
                Alert::error("chat-error", self.error.clone().unwrap_or_default())
            };
            area = area.child(alert.banner());
        }
        if let Some(goal) = &chat.goal {
            area = area.child(goals::banner(goal, chat, gutter, cx));
        }
        let paginated = !private_mode && !reviewer && !side_only && !(narrow && sidebar);
        let layout = paginated
            .then(|| {
                chat.messages
                    .last()
                    .map(|message| self.history.layout(&message.id))
            })
            .flatten();
        let load = (paginated
            && chat.more
            && !self.offline
            && !modal_open
            && !self.history.loading
            && !self.history.failed)
            .then(|| self.web.notify.clone())
            .flatten();
        let generation = self.generation;
        let scroll = self.scroll.clone();
        let mut history = div()
            .on_children_prepainted(move |_, _, _| {
                if let Some(notify) = &load
                    && scroll.offset().y >= -px(160.)
                {
                    let notify = notify.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        notify(Event::LoadOlder(generation));
                    });
                }
            })
            .id("transcript")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(px(gutter))
            .py_4()
            .gap_2()
            .when(self.history.failed && paginated, |history| {
                history.on_scroll(cx.listener(|this, _, _, cx| {
                    this.history.failed = false;
                    this.error = None;
                    cx.notify();
                }))
            });
        if empty {
            if intro {
                history = history.child(self.welcome(narrow, disconnected, cx));
            } else {
                let info = if archived {
                    tr("Diese Unterhaltung ist archiviert.")
                } else if agent.is_some() {
                    tr("Diese Unterhaltung ist schreibgeschützt.")
                } else {
                    tr("Unterhaltung wird geladen …")
                };
                history =
                    history.child(Empty::new().flex_1().header(
                        EmptyHeader::new().description(EmptyDescription::new().child(info)),
                    ));
            }
        }
        if let Some(a) = agent.filter(|a| !a.task_sources.is_empty()) {
            let sources = a.task_sources.clone();
            history = history.child(button(
                tr("GitHub-Quelle, Externer Kontext"),
                false,
                cx,
                move |_| create::sources(&sources),
            ));
        }
        let branchable =
            writable && !agent.is_some_and(|a| matches!(a.status.as_str(), "running" | "waiting"));
        let transcript_visible = !(modal_open || reviewer || side_only || narrow && sidebar);
        self.web.transcript(
            if transcript_visible {
                &chat.messages
            } else {
                &[]
            },
            retry
                .as_deref()
                .or(progress)
                .or(error)
                .filter(|_| transcript_visible),
        );
        if reviewer {
            history = history.child(button(
                tr("Freigabeprüfungen ansehen"),
                true,
                cx,
                Self::review_history,
            ));
        }
        if !reviewer {
            history =
                self.message_rows(history, id, &chat.messages, branchable, layout.as_ref(), cx);
        }
        if let Some(frame) = live {
            history = history.child(div().id("stream").flex_shrink_0().child(response::answer(
                &frame.model_name,
                &frame.provider_brand,
                &crate::markdown::parse_answer(&frame.text),
                None,
                None,
            )));
        }
        if let Some(label) = retry {
            history = history.child(response::retry(label));
        } else if let Some(label) = progress {
            history = if let Some(text) = thinking.filter(|_| label == tr("Denkt nach …")) {
                history.child(response::thinking(text))
            } else {
                history.child(response::pending(label))
            };
        }
        if let Some(e) = error {
            let mut notice = div()
                .flex()
                .flex_col()
                .items_start()
                .flex_shrink_0()
                .gap_2()
                .px_4()
                .py_2()
                .child(
                    div()
                        .text_color(color((0xad402b, 0xffac99)))
                        .child(e.to_owned()),
                );
            if let Some(input) = retry_input {
                let args = json!({"agentId":id, "id":input});
                notice = notice.child(
                    control("retry-turn", cx, move |this| {
                        this.request(RESUME, args.clone())
                    })
                    .label(tr("Erneut versuchen"))
                    .disabled(self.offline || self.pending.is_some()),
                );
            } else if failed_private.is_some() {
                notice = notice.child(
                    control("retry-private", cx, Self::retry_private)
                        .label(tr("Erneut versuchen"))
                        .disabled(private_busy || editor_locked),
                );
            }
            history = history.child(notice);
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
                                .child(format!("{}, {}", tr("Wartet"), input.label())),
                        )
                        .child(button(tr("Entfernen"), false, cx, move |this| {
                            this.request(CANCEL, args.clone())
                        })),
                );
            }
        }
        if writable || continuing {
            for item in self.outbox.items().iter().filter(|i| i.agent_id == id) {
                let state = match item.status {
                    Status::Sending => tr("Wird gesendet …"),
                    Status::Unconfirmed => {
                        tr("Übernahme noch nicht bestätigt. Wird erneut versucht.")
                    }
                    Status::Accepted => tr("Vom Server übernommen"),
                    Status::Failed => tr("Nicht gesendet"),
                };
                let receipt = item.id.clone();
                let tone = if item.status == Status::Failed {
                    (0xab4326, 0xffac92)
                } else {
                    MUTED
                };
                let mut row = div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .items_center()
                    .gap_1()
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(color(tone))
                    .child(if item.error.is_empty() {
                        state.to_string()
                    } else {
                        item.error.clone()
                    });
                if item.retryable() {
                    row = row.child(action(
                        tr("Erneut senden"),
                        Glyph::ArrowUp,
                        cx,
                        move |this| this.outbox.retry(&receipt),
                    ));
                }
                history = history.child(
                    div()
                        .id(SharedString::from(format!("outgoing/{}", item.id)))
                        .child(
                            message(tr("Du"), &item.text, true)
                                .when(!item.text.is_empty(), |prompt| {
                                    prompt.footer(message_actions(&item.text))
                                }),
                        ),
                );
                history = history.child(row);
            }
        }
        if writable {
            for question in chat.open_questions() {
                history = history.child(self.question(question, cx));
            }
        }
        let staged = private
            .map(|p| &p.uploads)
            .or_else(|| self.uploads.get(editor_owner))
            .filter(|files| !files.is_empty() && reply.is_none());
        let rounded_overlap =
            show_editor && !inline && commands.is_none() && staged.is_none() && reply.is_none();
        if rounded_overlap {
            // The scroll surface extends behind the rounded frame. Leave room
            // to bring the last line fully above it when scrolled to the bottom.
            history = history.child(div().flex_shrink_0().h(px(composer::RADIUS)));
        }
        area = match layout {
            Some(layout) => area.child(layout.viewport(self.scroll.clone(), history).when(
                self.history.loading,
                |viewport| {
                    viewport.child(
                        div()
                            .absolute()
                            .top_1()
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .rounded(px(8.))
                                    .bg(color(SURFACE))
                                    .px_2()
                                    .text_xs()
                                    .text_color(color(MUTED))
                                    .child(tr("Wird geladen …")),
                            ),
                    )
                },
            )),
            None => area.child(history),
        };
        let allow_file = reply.is_none() && private.is_none_or(|p| p.session.uploads);
        let busy = queue || private_busy;
        self.web.draft_placeholder(busy && reply.is_none());
        self.web.show_attachment(
            allow_file
                && editor_visible
                && self.pending.is_none()
                && private.is_none_or(|p| !p.locked()),
        );
        if inline && !side_only && !(narrow && sidebar) {
            area = area.child(div().mx(px(gutter)).mb(px(bottom)).flex_shrink_0().child(
                forms::inline_view(
                    width - wide_sidebar - side_width - 2. * gutter,
                    f32::from(window.visual_viewport_bounds().size.height),
                ),
            ));
        } else if show_editor {
            area = area.children(commands);
            if let Some(files) = staged {
                area = area.child(
                    div().flex_shrink_0().mx(px(gutter)).mb_1().child(
                        files::attachment_row(format!("draft-attachments/{editor_owner}"))
                            .children(
                                files
                                    .iter()
                                    .map(|file| self.draft_attachment(editor_owner, file, cx)),
                            ),
                    ),
                );
            }
            if let Some(q) = reply {
                area = area.child(
                    div()
                        .mx(px(gutter))
                        .py_1()
                        .text_sm()
                        .text_color(color(MUTED))
                        .flex_shrink_0()
                        .flex()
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
                        })),
                );
            }
            let can_send = !editor_locked
                && (private.is_some() || !self.offline && self.pending.is_none())
                && (self.web.has_text() || staged.is_some());
            let (send_label, send_icon) = if busy {
                (tr("Anweisung senden"), Glyph::CornerUpRight)
            } else {
                (tr("Senden"), Glyph::ArrowUp)
            };
            let send = composer::send(send_label, send_icon, can_send, cx, |this| {
                this.compose(false)
            });
            let toolbar = composer::toolbar("chat-toolbar")
                .when(allow_file, |d| {
                    d.content(
                        div()
                            .relative()
                            .flex()
                            .size(px(36.))
                            .items_center()
                            .justify_center()
                            .child(icon(Glyph::Paperclip, 18., MUTED))
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .child(composer::browser_slot("attach-files")),
                            ),
                    )
                })
                .when(
                    home || (writable
                        && forms::text(&self.chat.conversation_models["main"], "modelId")
                            .is_empty()),
                    |d| d.child(self.composer_model(narrow, cx)),
                )
                .content(div().flex_1())
                .when(home && !narrow, |d| d.content(self.network_switch(cx)))
                .when(queue, |d| {
                    d.child(action(tr("Einreihen"), Glyph::Plus, cx, |this| {
                        this.compose(true)
                    }))
                })
                .content(send);
            area = area.child(
                div()
                    .mx(px(gutter))
                    .mb(px(bottom))
                    .flex_shrink_0()
                    .when(rounded_overlap, |d| d.mt(px(-composer::RADIUS)))
                    .child(composer::surface(
                        "chat-composer",
                        "draft",
                        width - wide_sidebar - side_width - 2. * gutter - 2.,
                        BACKGROUND,
                        toolbar,
                    )),
            );
        }
        root.when(sidebar, |root| root.child(self.sidebar(narrow, cx)))
            .when(!(side_only || narrow && self.menu), |root| root.child(area))
            .when(self.side.is_some(), |root| {
                root.child(self.side_panel(side_width, cx))
            })
    }
}

fn init_ui(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../NotoSans.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../NotoSans-Bold.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../NotoSans-Italic.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../NotoSans-BoldItalic.ttf").as_slice()),
            Cow::Borrowed(include_bytes!("../JetBrainsMono.ttf").as_slice()),
        ])
        .expect("embedded fonts");
    gpui_kit::init(cx);
    cx.set_reduce_motion(
        crate::browser::window()
            .match_media("(prefers-reduced-motion: reduce)")
            .ok()
            .flatten()
            .is_some_and(|media| media.matches()),
    );
    apply_theme(cx);
}

#[wasm_bindgen]
pub async fn start(session: Option<String>) {
    crate::appearance::current().apply();
    forms::mount();
    gpui_kit::platform::web_init();
    gpui_kit::platform::single_threaded_web()
        .with_assets(ChatAssets)
        .run(move |cx: &mut App| {
            init_ui(cx);
            gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                dialogs::install(window, cx);
                crate::appearance::follow_system(|| {
                    dialogs::in_window(|window, cx| {
                        apply_theme(cx);
                        window.refresh();
                    })
                });
                response::install_copy(window, cx);
                cx.new(|cx| {
                    let entity = cx.weak_entity();
                    let app = cx.to_async();
                    wasm_bindgen_futures::spawn_local(async move {
                        let Some(account) = forms::account(session).await else {
                            return;
                        };
                        let guard = entity.clone();
                        let connection = app.clone();
                        let _ = entity.update(
                            &mut app.clone(),
                            move |workspace: &mut Workspace, cx| {
                                workspace.account = account;
                                let id = workspace.account["id"].as_str().unwrap_or_default();
                                workspace.web.connect(
                                    id,
                                    Rc::new(move |event| {
                                        let _ = guard.update(
                                            &mut connection.clone(),
                                            |this: &mut Workspace, cx| {
                                                if let Err(e) = this.receive(event) {
                                                    this.error = Some(e.to_string())
                                                }
                                                cx.notify();
                                            },
                                        );
                                    }),
                                );
                                let notify = workspace.web.notify.clone().unwrap();
                                workspace.outbox = Outbox::open(id, move |event| {
                                    let notify = notify.clone();
                                    wasm_bindgen_futures::spawn_local(async move {
                                        notify(Event::Delivery(event))
                                    });
                                });
                                cx.notify();
                            },
                        );
                    });
                    Workspace::default()
                })
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
