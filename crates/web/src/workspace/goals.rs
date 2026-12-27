//! The status view uses the conversation already on screen. Only committed
//! results count, never tentative stream fragments or internal review messages.
use super::*;
use forms::{append, text};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Element,
    js_sys::{Date, Function, RegExp},
};

const DISCARD: &str = "cancelGoal";

pub fn status(key: &str) -> &str {
    zentrale_transcript::activity::value_label(key, crate::appearance::current().english)
}
pub fn label<'a>(goal: &'a Goal, chat: &Conversation) -> &'a str {
    if goal.status == "active"
        && chat
            .agent_run_state
            .as_ref()
            .is_some_and(|r| r.phase == "goal_review")
    {
        status("reviewing")
    } else {
        status(&goal.status)
    }
}

pub(super) fn banner(
    goal: &Goal,
    chat: &Conversation,
    gutter: f32,
    cx: &mut Context<Workspace>,
) -> gpui_kit::Div {
    let active = goal.status == "active";
    let tone = if active { ACCENT } else { MUTED };
    let objective = goal
        .objective
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    div().mx(px(gutter)).pt_2().flex_shrink_0().child(
        control("goal", cx, Workspace::status)
            .ghost()
            .accessibility_label(tr("Ziel"))
            .h_auto()
            .w_full()
            .justify_start()
            .rounded(px(9.))
            .border_1()
            .border_color(color(LINE))
            .bg(color(SURFACE))
            .px_3()
            .py_2()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .size(px(30.))
                            .rounded(px(7.))
                            .bg(color(if active { TINT } else { CODE }))
                            .child(icon(Glyph::ClipboardList, 16., tone)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_xs()
                                    .child(
                                        div()
                                            .font_weight(gpui_kit::FontWeight::BOLD)
                                            .child(tr("Ziel")),
                                    )
                                    .child(
                                        div()
                                            .text_color(color(tone))
                                            .child(label(goal, chat).to_owned()),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_sm()
                                    .text_left()
                                    .whitespace_normal()
                                    .line_clamp(2)
                                    .child(objective),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(icon(Glyph::ChevronRight, 15., MUTED)),
                    ),
            ),
    )
}

pub fn summary(goal: &Goal) -> String {
    [
        Some(goal.objective.as_str()),
        goal.reason.as_deref(),
        goal.evidence.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join("\n\n")
}

fn actions(parent: &Element, goal: &Goal, agent: &Item, phase: &str) {
    if zentrale_engine::goal::terminal(&goal.status) {
        return;
    }
    let buttons = append(parent, "fieldset", "");
    let action = |name, query: &'static str| {
        let args = json!({"agentId":agent.id,"goalId":goal.id});
        let click = Closure::<dyn Fn(web_sys::Event)>::new(move |e: web_sys::Event| {
            let Some(group) = e
                .current_target()
                .and_then(|b| b.dyn_into::<Element>().ok())
            else {
                return;
            };
            let Some(group) = group.parent_element() else {
                return;
            };
            if !group.is_connected() || group.has_attribute("disabled") {
                return;
            }
            group.set_attribute("disabled", "").unwrap();
            let args = args.clone();
            spawn_local(async move {
                let result = crate::browser::post(query, args).await;
                let _ = group.remove_attribute("disabled");
                if let Some(error) = group.next_element_sibling() {
                    error.set_text_content(result.err().as_deref().map(reason_text))
                }
            });
        });
        let b: web_sys::HtmlButtonElement = append(&buttons, "button", tr(name)).unchecked_into();
        b.set_type("button");
        b.set_onclick(Some(click.into_js_value().unchecked_ref()));
    };
    if goal.status == "active" {
        action("Ziel pausieren", STOP);
    }
    if agent.status != "running" && agent.role == "main" {
        let blocked = agent.status == "error"
            && (phase == "cyber_policy"
                || agent.error.as_deref().is_some_and(|s| {
                    s.strip_prefix("provider did not complete the response (cyber_policy")
                        .is_some_and(|tail| tail.starts_with([';', ')']))
                }));
        if !blocked && zentrale_engine::goal::resumable(&goal.status) {
            action("Ziel fortsetzen", RESUME);
        }
        action("Ziel verwerfen", DISCARD);
    }
    append(parent, "output", "")
        .set_attribute("role", "alert")
        .unwrap();
}

fn reason_text(message: &str) -> &str {
    if crate::appearance::current().english {
        message
    } else {
        crate::translation::german_error(message)
    }
}

fn goal_body(card: &Element, goal: &Goal) {
    append(card, "p", &goal.objective);
    if let Some(reason) = goal.reason.as_deref().filter(|s| !s.is_empty()) {
        let line = append(card, "p", reason_text(reason));
        if goal.status == "blocked" {
            line.set_attribute("role", "status").unwrap()
        }
    }
    if let Some(evidence) = goal.evidence.as_deref().filter(|s| !s.is_empty()) {
        append(card, "small", tr("Geprüfte Belege"));
        append(card, "p", evidence);
    }
}

// The timestamp belongs to an authenticated reader of a persisted chat.
// A tab which was left open must never move another tab's marker backwards.
pub struct Visit {
    since: f64,
    save: Closure<dyn Fn()>,
    panel: Option<u64>,
}
impl Visit {
    pub fn new(user: &str, agent: &str) -> Self {
        let window = crate::browser::window();
        let storage = window
            .local_storage()
            .ok()
            .flatten()
            .filter(|_| !user.is_empty() && !agent.is_empty());
        let key = format!("zentrale-task-visit:{user}:{agent}");
        let read = |store: &web_sys::Storage, k: &str| {
            store
                .get_item(k)
                .ok()
                .flatten()
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or_default()
        };
        let since = storage.as_ref().map_or(0., |s| read(s, &key));
        let entered = Date::now();
        let save = Closure::<dyn Fn()>::new(move || {
            if let Some(store) = &storage {
                let _ = store.set_item(&key, &read(store, &key).max(entered).to_string());
            }
        });
        let _ = window.add_event_listener_with_callback("pagehide", save.as_ref().unchecked_ref());
        Self {
            since,
            save,
            panel: None,
        }
    }

    pub fn title(&self) -> String {
        tr(if self.since > 0. {
            "Stand seit deinem letzten Besuch"
        } else {
            "Aktueller Stand"
        })
        .into()
    }
}
impl Drop for Visit {
    fn drop(&mut self) {
        let save: &Function = self.save.as_ref().unchecked_ref();
        let _ = crate::browser::window().remove_event_listener_with_callback("pagehide", save);
        let _ = save.call0(&JsValue::NULL);
    }
}

impl Visit {
    fn show(&self, root: &Element, chat: &Conversation, jump: impl Fn(&str, &str) + 'static) {
        root.set_text_content(None);
        root.set_class_name("task-recap");
        let Some(agent) = &chat.agent else { return };
        if let Some(goal) = &chat.goal {
            let card = append(root, "section", "");
            card.set_attribute("aria-label", tr("Zielstatus")).unwrap();
            let heading = tr(if goal.id.starts_with("codex-goal:") {
                "Arbeitsziel"
            } else {
                "Gespeichertes Arbeitsziel"
            });
            append(&card, "h3", &format!("{heading}, {}", label(goal, chat)));
            goal_body(&card, goal);
            if chat.can_write() {
                actions(
                    &card,
                    goal,
                    agent,
                    chat.agent_run_state.as_ref().map_or("", |r| &r.phase),
                )
            }
        } else {
            append(root, "p", tr("Noch kein Ziel gesetzt"));
        }
        let jump = Rc::new(jump);
        let link = |kind: &'static str, id: &str, caption: &str, detail: &str| {
            let container = append(root, "div", "");
            let (jump, id) = (jump.clone(), id.to_owned());
            menu::button(&container, caption, move || jump(kind, &id));
            if !detail.is_empty() {
                append(&container, "p", detail);
            }
        };
        let latest = chat
            .messages
            .iter()
            .filter_map(|m| {
                let time = Date::parse(&m.created_at);
                if time <= self.since || !time.is_finite() {
                    return None;
                }
                let content = match m.role.as_str() {
                    "assistant" => Cow::Borrowed(m.content.as_str()),
                    "event" => {
                        let report: Value = serde_json::from_str(&m.content).ok()?;
                        if report["kind"] != "subagent_report" {
                            return None;
                        }
                        Cow::Owned(text(&report, "text").to_owned())
                    }
                    _ => return None,
                };
                (!content.trim().is_empty()).then_some((time as u64, &m.id, content))
            })
            .max_by_key(|r| r.0);
        if let Some((_, id, result)) = latest {
            link(
                "message",
                id,
                tr("Letztes Ergebnis"),
                &result.chars().take(1000).collect::<String>(),
            )
        }
        if let Some(q) = chat.open_questions().next() {
            link(
                "question",
                &q.id,
                &format!("{}, {}", tr("Offene Rückfrage"), q.title),
                "",
            )
        }
        let test = RegExp::new(
            r"\b(?:(?:go|npm|pnpm|cargo|bun|yarn)\s+(?:run\s+)?test|pytest|playwright|vitest)\b",
            "",
        );
        if let Some(job) = chat
            .jobs
            .iter()
            .filter(|j| {
                Date::parse(text(j, "startedAt")) > self.since && test.test(text(j, "command"))
            })
            .max_by_key(|j| Date::parse(text(j, "startedAt")) as u64)
        {
            link(
                "job",
                text(job, "id"),
                tr("Letzter Testlauf"),
                &format!(
                    "{}, {}",
                    status(text(job, "status")),
                    text(job, "command").chars().take(200).collect::<String>()
                ),
            );
        }
    }
}

impl Workspace {
    pub(super) fn has_status(&self) -> bool {
        self.private.is_none()
            && self.chat.agent.as_ref().is_some_and(|a| {
                a.role == "main" || (a.role == "subagent" && self.chat.goal.is_some())
            })
    }

    pub(super) fn status(&mut self) {
        if let Some(visit) = &mut self.visit {
            let form = Form::new(&visit.title(), tr("Schließen"), "", json!({}));
            append(&form.controls, "div", "").set_id("chat-status");
            visit.panel = Some(forms::generation());
            form.save();
            self.refresh_status()
        }
    }

    pub(super) fn refresh_status(&mut self) {
        if !self.has_status() {
            if self.visit.take().and_then(|v| v.panel) == Some(forms::generation())
                && crate::browser::window()
                    .document()
                    .unwrap()
                    .get_element_by_id("chat-status")
                    .is_some()
            {
                forms::close();
            }
            return;
        }
        let agent = self.chat.agent.as_ref().unwrap();
        let visit = self
            .visit
            .get_or_insert_with(|| Visit::new(text(&self.account, "id"), &agent.id));
        if visit.panel != Some(forms::generation()) {
            return;
        }
        let Some(root) = crate::browser::window()
            .document()
            .unwrap()
            .get_element_by_id("chat-status")
        else {
            return;
        };
        let scroll = self.scroll.clone();
        let offset = usize::from(!agent.task_sources.is_empty());
        let order: Vec<_> = self
            .chat
            .messages
            .iter()
            .rev()
            .map(|m| m.id.clone())
            .collect();
        visit.show(&root, &self.chat, move |kind, id| {
            forms::close();
            match kind {
                "job" => Self::job(json!({"id":id})),
                "message" => {
                    if let Some(i) = order.iter().position(|k| k == id) {
                        scroll.scroll_to_top_of_item(i + offset)
                    }
                }
                _ => scroll.scroll_to_bottom(),
            }
        });
    }
}
