//! Search the authorized directory, including conversations outside the sidebar.
//! Search terms and results stay in this dialog, independent of chat drafts.
use super::*;
use forms::{rows, text};
use gpui_kit::component::{
    WindowExt as _,
    command::{Command, CommandItem, CommandState},
    dialog::DialogId,
};
use std::cell::{Cell, RefCell};
use web_sys::{
    HtmlElement,
    js_sys::{JsString, RegExp},
};

thread_local! {
    static ACTIVE: Cell<Option<(DialogId, bool)>> = const { Cell::new(None) };
    static TRIGGER: RefCell<Option<HtmlElement>> = const { RefCell::new(None) };
}

struct Entry {
    target: String,
    title: String,
    hint: String,
    recent: bool,
    name: String,
    terms: String,
}

fn fold(value: &str) -> String {
    thread_local! { static MARKS: RegExp = RegExp::new(r"\p{M}+", "gu"); }
    let raw = JsString::from(value).normalize("NFD");
    let plain = MARKS.with(|pattern| String::from(raw.replace_by_pattern(pattern, "")));
    plain
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

impl Entry {
    fn rank(&self, query: &str) -> Option<u8> {
        if query.is_empty() {
            return self.recent.then_some(0);
        }
        if self.name == query {
            return Some(0);
        }
        if self.name.starts_with(query) {
            return Some(1);
        }
        if self.name.contains(query) {
            return Some(2);
        }
        if query
            .split_whitespace()
            .all(|term| self.terms.contains(term))
        {
            return Some(3);
        }
        let mut chars = self.name.chars();
        (!query.contains(' ') && query.chars().all(|c| chars.any(|next| next == c))).then_some(4)
    }
}

fn entries(data: &Value, actions: &Value) -> Vec<Entry> {
    let mut list = Vec::new();
    let mut add = |target: String, title: &str, hint: &str, group, recent| {
        let title = if title.is_empty() {
            target.rsplit('/').next().unwrap_or(&target)
        } else {
            title
        };
        let name = fold(title);
        let terms = fold(&format!("{title} {hint} {group}"));
        list.push(Entry {
            title: title.into(),
            target,
            hint: hint.into(),
            recent,
            name,
            terms,
        })
    };
    for action in rows(actions, "commands") {
        let key = text(action, "id");
        add(
            key.into(),
            text(action, "label"),
            if key.starts_with('/') {
                key
            } else {
                text(action, "hint")
            },
            action["keywords"]
                .as_str()
                .unwrap_or_else(|| tr("Aktionen")),
            true,
        );
    }
    let chats = rows(data, "conversationDirectory");
    let section_title = tr("Unterhaltungen");
    let kind = tr("Regulärer Chat");
    let mut recent = 0;
    for chat in chats {
        let id = text(chat, "id");
        if !valid_id(id) {
            continue;
        }
        let mut context = text(chat, "projectName");
        recent += 1;
        if context.is_empty() {
            context = kind
        }
        add(
            Route::Chat(id.into()).path(),
            text(chat, "name"),
            context,
            section_title,
            recent <= 8,
        );
    }
    list
}

fn closed() -> Option<HtmlElement> {
    if let Some((_, true)) = ACTIVE.take() {
        crate::watch::close();
    }
    let _ = overlay().remove_attribute("data-kit-palette");
    TRIGGER.take()
}

fn overlay() -> web_sys::Element {
    crate::browser::window()
        .document()
        .unwrap()
        .document_element()
        .unwrap()
}

pub(crate) fn dismiss() {
    dialogs::in_window(|window, cx| {
        if let Some((id, _)) = ACTIVE.get() {
            let trigger = closed();
            window.close_dialog_by_id(id, cx);
            dialogs::restore_focus(window, trigger);
        }
    });
}

pub(super) fn open(actions: Value, include_chats: bool, run: impl Fn(String) + 'static) {
    let source = Rc::new(RefCell::new(entries(&Value::Null, &actions)));
    let run: Rc<dyn Fn(String)> = Rc::new(run);
    let scope = forms::generation();
    dialogs::in_window(move |window, cx| {
        if scope != forms::generation()
            || (forms::is_open() && (include_chats || !forms::in_settings()))
            || window.has_active_dialog(cx)
        {
            return;
        }
        TRIGGER.set(
            overlay()
                .owner_document()
                .and_then(|doc| doc.active_element())
                .filter(|node| matches!(node.id().as_str(), "draft" | "side-draft"))
                .map(JsCast::unchecked_into),
        );
        let state = cx.new(|cx| CommandState::new(window, cx));
        let initial_focus = Cell::new(true);
        let error = Rc::new(RefCell::new(String::new()));
        let visible = source.clone();
        let problem = error.clone();
        let id = window.open_dialog(cx, move |dialog, window, cx| {
            let query = fold(&state.read(cx).query(cx));
            let list = visible.borrow();
            let mut matches: Vec<_> = list
                .iter()
                .filter_map(|row| row.rank(&query).map(|rank| (rank, row)))
                .collect();
            matches.sort_by_key(|(rank, _)| *rank);
            let targets: Vec<_> = matches.iter().map(|(_, row)| row.target.clone()).collect();
            let run = run.clone();
            let caption = tr(if include_chats {
                "Aktionen und Unterhaltungen suchen"
            } else {
                "Einstellungen durchsuchen"
            });
            let mut palette = Command::new(&state)
                .filterable(false)
                .bordered(false)
                .placeholder(caption)
                .aria_label(caption)
                .max_h(px(
                    (f32::from(window.viewport_size().height) * 0.6).min(460.)
                ))
                .empty(|_, _, _| tr("Keine Treffer"))
                .on_query(|_, window, _| window.refresh())
                .on_confirm(move |index, window, cx| {
                    let Some(target) = targets.get(index.row).cloned() else {
                        return;
                    };
                    let _ = closed();
                    window.close_dialog(cx);
                    wasm_bindgen_futures::spawn_local({
                        let run = run.clone();
                        async move { run(target) }
                    });
                });
            let hint_width = if window.viewport_size().width < px(560.) {
                100.
            } else {
                224.
            };
            for (_, row) in matches {
                let (title, hint) = (row.title.clone(), row.hint.clone());
                palette =
                    palette.item(CommandItem::new().label(title.clone()).child(move |_, _| {
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(div().min_w_0().flex_1().truncate().child(title.clone()))
                            .when(!hint.is_empty(), |row| {
                                row.child(
                                    div()
                                        .max_w(px(hint_width))
                                        .truncate()
                                        .px_2()
                                        .py(px(2.))
                                        .rounded_md()
                                        .bg(color(CODE))
                                        .text_xs()
                                        .text_color(color(MUTED))
                                        .child(hint.clone()),
                                )
                            })
                    }));
            }
            if initial_focus.replace(false) {
                state.update(cx, |state, cx| state.focus(window, cx));
            }
            dialogs::surface(dialog)
                .title(dialogs::heading(
                    tr(if include_chats {
                        "Befehlspalette"
                    } else {
                        "Einstellungen"
                    })
                    .to_owned(),
                    Glyph::Search,
                    false,
                ))
                .width(px(668.))
                .close_button(true)
                .child(palette)
                .when(!problem.borrow().is_empty(), |dialog| {
                    dialog.child(
                        div()
                            .text_sm()
                            .text_color(color(MUTED))
                            .child(problem.borrow().clone()),
                    )
                })
                .on_close(|_, window, _| dialogs::restore_focus(window, closed()))
        });
        ACTIVE.set(Some((id, include_chats)));
        let _ = overlay().set_attribute("data-kit-palette", "");
        if include_chats {
            crate::watch::subscribe(
                "conversationDirectory",
                json!({}),
                move |result| {
                    *source.borrow_mut() = entries(&result["data"], &actions);
                    *error.borrow_mut() = text(&result["errors"][0], "message").into();
                    dialogs::in_window(|window, _| window.refresh());
                },
                || {},
            );
        }
    });
}
