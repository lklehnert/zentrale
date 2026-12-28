//! Tool receipts and file changes belong beside the messages that produced them.
use super::super::*;
use forms::text;
use gpui_kit::{
    Div, FontWeight, Stateful,
    component::{accordion::Accordion, tooltip::Tooltip},
};
use std::collections::HashSet;
use zentrale_transcript::activity::{Part, View, receipt_success, summary_success};

#[derive(Default)]
pub(in crate::workspace) struct Expansions {
    chat: String,
    open: HashSet<String>,
    diff_limits: HashMap<String, usize>,
}

impl Expansions {
    pub(in crate::workspace) fn bind(&mut self, chat: &str) {
        if self.chat != chat {
            self.chat = chat.into();
            self.open.clear();
            self.diff_limits.clear();
        }
    }
}

pub(in crate::workspace) fn has_details(message: &Message) -> bool {
    message.role == "tool"
        || !message.activities.is_empty()
        || !message.changes.is_empty()
        || message.change.is_some()
}

pub(in crate::workspace) fn take_rows(rows: &mut Vec<Stateful<Div>>) -> Option<Div> {
    (!rows.is_empty()).then(|| {
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .min_w_0()
            .gap_0p5()
            .children(std::mem::take(rows))
    })
}

impl Workspace {
    pub(in crate::workspace) fn inline_activity(
        &self,
        message: &Message,
        cx: &mut Context<Self>,
    ) -> Accordion {
        let display = crate::appearance::current();
        let view = View {
            english: display.english,
            diagnostics: display.diagnostics,
        };
        let key = row_key(message);
        let tool = message.tool_name.as_deref().filter(|name| !name.is_empty());
        let entry = message.activities.first();
        let changes = if message.changes.is_empty() {
            message.change.as_slice()
        } else {
            &message.changes
        };
        let receipt = message.role == "tool" && !message.content.is_empty();
        if !receipt
            && entry.is_none()
            && let [change] = changes
        {
            return self.change_details(&key, change, cx);
        }
        let title = match (tool, entry) {
            (Some(name), _) => {
                view.tool_label(name, entry.map_or(&Value::Null, |v| &v["arguments"]))
            }
            (None, Some(entry)) if message.activities.len() == 1 => {
                view.tool_label(text(entry, "name"), &entry["arguments"])
            }
            _ => tr("Aktivitäten und Änderungen").into(),
        };
        let preview = match message.activities.as_slice() {
            [entry] => view.tool_summary(
                tool.unwrap_or_else(|| text(entry, "name")),
                &entry["arguments"],
                &entry["content"],
            ),
            [] => message.tool_command.as_ref().and_then(|command| {
                view.tool_summary(
                    tool.unwrap_or_default(),
                    &json!({"command":command}),
                    &Value::Null,
                )
            }),
            _ => None,
        };
        let success = match message.activities.as_slice() {
            [] if receipt => receipt_success(&json!(message.content)),
            [entry] => summary_success(entry).or_else(|| {
                receipt
                    .then(|| receipt_success(&json!(message.content)))
                    .flatten()
            }),
            entries if !entries.is_empty() => {
                let mut outcomes = entries.iter().map(summary_success);
                if outcomes.clone().any(|outcome| outcome == Some(false)) {
                    Some(false)
                } else {
                    outcomes
                        .all(|outcome| outcome == Some(true))
                        .then_some(true)
                }
            }
            _ => None,
        };
        let status = (message.role == "tool" || entry.is_some()).then(|| status_icon(success));
        let summary_only = !view.diagnostics
            && matches!(message.activities.as_slice(), [entry] if {
                let name = text(entry, "name");
                let content = &entry["content"];
                name == "share_list" && (content == "completed" || content["count"].is_number())
                    || matches!(name, "share_directory" | "share_search") && content == "completed" && preview.is_none()
            });
        let expandable = receipt || !changes.is_empty() || (entry.is_some() && !summary_only);
        self.disclosure(
            &key,
            title.clone(),
            preview,
            status,
            cx,
            expandable.then_some(|cx: &mut Context<Self>| {
                let mut body = stack();
                let mut empty = true;
                if receipt {
                    let call = message.tool_command.as_ref().map_or(
                        Value::Null,
                        |command| json!({"arguments":{"command":command}}),
                    );
                    let parts = view.entry(tool.unwrap_or_default(), &call, &message.content);
                    empty = parts.is_empty();
                    body = body.child(self.activity_parts(parts, &format!("{key}/receipt"), cx));
                }
                for (index, entry) in message.activities.iter().enumerate() {
                    let name = text(entry, "name");
                    let content = match &entry["content"] {
                        Value::String(text) => Cow::Borrowed(text.as_str()),
                        Value::Null => Cow::Borrowed(""),
                        value => Cow::Owned(value.to_string()),
                    };
                    let parts = view.entry(name, entry, &content);
                    if parts.is_empty() {
                        continue;
                    }
                    empty = false;
                    let label = view.tool_label(name, &entry["arguments"]);
                    body = body
                        .when(label != title, |body| body.child(caption(label)))
                        .child(self.activity_parts(parts, &format!("{key}/tool/{index}"), cx));
                }
                for (index, change) in changes.iter().enumerate() {
                    empty = false;
                    let change_key = format!("{key}/diff/{index}");
                    body = body.child(self.change_details(&change_key, change, cx));
                }
                body.when(empty, |body| {
                    body.child(caption(tr("Keine Aktivitätsdetails vorhanden.")))
                })
            }),
        )
    }

    fn change_details(&self, key: &str, change: &Value, cx: &mut Context<Self>) -> Accordion {
        self.disclosure(
            key,
            diff::title(change),
            None,
            None,
            cx,
            Some(|cx: &mut Context<Self>| {
                let limit = self
                    .activities
                    .diff_limits
                    .get(key)
                    .copied()
                    .unwrap_or(diff::PAGE);
                let key = key.to_owned();
                diff::show(
                    change,
                    limit,
                    cx.listener(move |workspace, _, _, cx| {
                        *workspace
                            .activities
                            .diff_limits
                            .entry(key.clone())
                            .or_insert(diff::PAGE) += diff::PAGE;
                        cx.notify();
                    }),
                )
            }),
        )
    }

    fn disclosure(
        &self,
        key: &str,
        title: String,
        preview: Option<String>,
        status: Option<Stateful<Div>>,
        cx: &mut Context<Self>,
        body: Option<impl FnOnce(&mut Context<Self>) -> Div>,
    ) -> Accordion {
        let expandable = body.is_some();
        let open = expandable && self.activities.open.contains(key);
        let content = body.filter(|_| open).map(|body| body(cx));
        let id = SharedString::from(key.to_owned());
        let key = key.to_owned();
        Accordion::new(id)
            .h_auto()
            .min_w_0()
            .xsmall()
            .bordered(false)
            .item(|item| {
                item.open(open)
                    .disabled(!expandable)
                    .bg(gpui_kit::transparent_black())
                    .title(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .children(status)
                            .child(div().max_w_full().truncate().child(title))
                            .when_some(preview, |label, preview| {
                                label.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(color(INK))
                                        .font_weight(FontWeight::NORMAL)
                                        .child(preview),
                                )
                            }),
                    )
                    .title_style(
                        div()
                            .h(px(26.))
                            .when(expandable, |d| d.cursor_pointer())
                            .px_1()
                            .py_0()
                            .text_color(color(MUTED))
                            .style()
                            .clone(),
                    )
                    .hover(|_| div().bg(color(CODE)).rounded_md().style().clone())
                    .when_some(content, |item, content| {
                        item.child(
                            div()
                                .ml_2()
                                .pl_3()
                                .py_2()
                                .border_l_1()
                                .border_color(color(LINE))
                                .child(content),
                        )
                    })
            })
            .on_toggle_click(cx.listener(move |workspace, indices: &[usize], _, cx| {
                if indices.is_empty() {
                    workspace.activities.open.remove(&key);
                } else {
                    workspace.activities.open.insert(key.clone());
                }
                cx.notify();
            }))
    }

    fn activity_parts(&self, parts: Vec<Part>, key: &str, cx: &mut Context<Self>) -> Div {
        use Part::*;
        let mut body = stack();
        for (index, part) in parts.into_iter().enumerate() {
            let key = format!("{key}/{index}");
            let element = match part {
                Text(text) | Number(text) | Time(text) => string(&text),
                Note(text) => caption(text),
                Mono(text) | Path(text) | Tool(text) => monospaced(&text),
                Status(text, "danger") => string(&text).text_color(color((0xad402b, 0xffac99))),
                Status(text, _) => string(&text),
                Markdown(text) => response::prose(&crate::markdown::parse(&text), true),
                Code {
                    text, label, style, ..
                } => code(&label, &text, style),
                Details(label, text) => div().child(self.disclosure(
                    &key,
                    label,
                    None,
                    None,
                    cx,
                    Some(|_: &mut Context<Self>| code("", &text, "")),
                )),
                Group(label, parts) => stack()
                    .child(caption(label))
                    .child(self.activity_parts(parts, &key, cx)),
                Fields(fields) => {
                    let mut group = stack().gap_1();
                    for (field, (label, parts)) in fields.into_iter().enumerate() {
                        group = group.child(
                            stack()
                                .gap_0()
                                .child(caption(label))
                                .child(self.activity_parts(parts, &format!("{key}/{field}"), cx)),
                        );
                    }
                    group
                }
                List { label, items, .. } => {
                    let mut group = stack().when(!label.is_empty(), |d| d.child(caption(label)));
                    for (item, parts) in items.into_iter().enumerate() {
                        group =
                            group.child(self.activity_parts(parts, &format!("{key}/{item}"), cx));
                    }
                    group
                }
                File(name, kind, directory) => div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(icon(
                        if directory {
                            Glyph::Folder
                        } else {
                            Glyph::FileText
                        },
                        14.,
                        MUTED,
                    ))
                    .child(monospaced(&name))
                    .child(caption(kind)),
                Link(url, title) => {
                    let title = if title.is_empty() { url.clone() } else { title };
                    if let Some(address) = response::web_url(&url) {
                        div().child(
                            kit_button("activity-link")
                                .link()
                                .justify_start()
                                .min_w_0()
                                .max_w_full()
                                .child(div().truncate().child(title.clone()))
                                .accessibility_label(title)
                                .tooltip(address.hostname())
                                .on_click(move |_, _, _| response::open(&url)),
                        )
                    } else {
                        string(&title)
                    }
                }
            };
            body = body.child(element.id(SharedString::from(key)));
        }
        body
    }
}

fn status_icon(success: Option<bool>) -> Stateful<Div> {
    div()
        .id("tool-status")
        .size(px(14.))
        .flex_shrink_0()
        .when_some(success, |slot, success| {
            let (glyph, tone, label) = if success {
                (Glyph::Check, (0x28734d, 0x80d7a4), tr("Erfolgreich"))
            } else {
                (Glyph::X, (0xb2342d, 0xffa497), tr("Fehlgeschlagen"))
            };
            slot.child(icon(glyph, 14., tone))
                .tooltip(move |_, cx| cx.new(|_| Tooltip::new(label)).into())
        })
}

fn row_key(message: &Message) -> String {
    format!("activity/{}", message.id)
}

fn stack() -> Div {
    div().flex().flex_col().min_w_0().gap_2().text_sm()
}

fn string(text: &str) -> Div {
    div()
        .min_w_0()
        .child(response::SelectableRun::plain("activity-text", text))
}

fn caption(text: impl Into<SharedString>) -> Div {
    let text: SharedString = text.into();
    div()
        .min_w_0()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(MUTED))
        .child(text)
}

fn monospaced(text: &str) -> Div {
    string(text).font_family("JetBrains Mono")
}

fn code(label: &str, text: &str, language: &str) -> Div {
    stack()
        .when(!label.is_empty(), |d| d.child(caption(label.to_owned())))
        .child(
            div()
                .min_w_0()
                .bg(color(CODE))
                .rounded_md()
                .p_2()
                .font_family("JetBrains Mono")
                .child(response::SelectableRun::code(
                    "activity-code",
                    text,
                    language,
                )),
        )
}
