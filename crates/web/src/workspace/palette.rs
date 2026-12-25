//! Search the authorized directory, including conversations outside the sidebar.
//! Search terms and results stay in this dialog, independent of chat drafts.
use super::*;
use forms::{Submitted, append, element, rows, text};
use web_sys::{
    HtmlButtonElement, HtmlInputElement, KeyboardEvent,
    js_sys::{JsString, RegExp},
};

struct Entry {
    target: String,
    title: String,
    hint: String,
    group: &'static str,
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
            group,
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
                tr("Aktion")
            },
            tr("Aktionen"),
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

fn input() -> HtmlInputElement {
    element("palette-search").unchecked_into()
}

fn active() -> Option<HtmlButtonElement> {
    element("results")
        .query_selector("[data-focused]")
        .ok()
        .flatten()
        .map(JsCast::unchecked_into)
}

fn highlight(index: usize) {
    let input = input();
    if let Some(old) = active() {
        old.remove_attribute("data-focused").unwrap();
        old.set_attribute("aria-selected", "false").unwrap();
    }
    let id = format!("option-{index}");
    let row = element(&id);
    row.set_attribute("data-focused", "true").unwrap();
    row.set_attribute("aria-selected", "true").unwrap();
    input.set_attribute("aria-activedescendant", &id).unwrap();
    let list = element("results");
    let rect = row.get_bounding_client_rect();
    let bounds = list.get_bounding_client_rect();
    let shift = (rect.bottom() - bounds.bottom()).max(0.) + (rect.top() - bounds.top()).min(0.);
    list.set_scroll_top(list.scroll_top() + shift.round() as i32);
}

fn render(entries: &[Entry]) {
    let query = fold(&input().value());
    let mut matches: Vec<_> = entries
        .iter()
        .filter_map(|row| row.rank(&query).map(|rank| (rank, row)))
        .collect();
    matches.sort_by_key(|(rank, _)| *rank);
    let list = element("results");
    list.set_text_content(None);
    list.set_scroll_top(0);
    let mut group = list.clone();
    let mut last = "";
    for (i, (_, row)) in matches.iter().enumerate() {
        if query.is_empty() && row.group != last {
            last = row.group;
            group = append(&list, "div", "");
            group.set_attribute("role", "group").unwrap();
            group.set_attribute("aria-label", last).unwrap();
            if entries.iter().any(|entry| entry.group != last) {
                append(&group, "strong", last);
            }
        }
        let button = Form::action(&group, "", &row.target);
        button.set_id(&format!("option-{i}"));
        button.set_tab_index(-1);
        button.set_attribute("role", "option").unwrap();
        button.set_attribute("aria-selected", "false").unwrap();
        append(&button, "span", &row.title);
        if !query.is_empty() || row.target.starts_with('/') {
            append(&button, "small", &row.hint);
        }
    }
    if matches.is_empty() {
        let _ = input().remove_attribute("aria-activedescendant");
        element("feedback").set_text_content(Some(tr("Keine Treffer")));
    } else {
        element("feedback").set_text_content(None);
        highlight(0);
    }
}

fn key(event: KeyboardEvent) {
    if event.is_composing() {
        return;
    }
    let key = event.key();
    if !matches!(key.as_str(), "ArrowDown" | "ArrowUp" | "Enter") {
        return;
    }
    event.prevent_default();
    let Some(row) = active() else { return };
    if key == "Enter" {
        row.click();
        return;
    }
    let n = element("results")
        .query_selector_all("[role=option]")
        .unwrap()
        .length() as usize;
    let i: usize = row.id()["option-".len()..].parse().unwrap();
    highlight(if key == "ArrowDown" {
        (i + 1) % n
    } else {
        (i + n - 1) % n
    });
}

pub(super) fn open(actions: Value, include_chats: bool, run: impl Fn(String) + 'static) {
    let form = Form::new(
        if include_chats {
            tr("Befehlspalette")
        } else {
            tr("Aktionen")
        },
        tr("Öffnen"),
        "",
        json!({}),
    )
    .field(
        "filter",
        if include_chats {
            tr("Aktionen und Unterhaltungen suchen")
        } else {
            tr("Suchen")
        },
        "blank",
        "",
    );
    let search: HtmlInputElement = form.control("filter");
    search.set_id("palette-search");
    search.set_attribute("aria-controls", "results").unwrap();
    search.set_attribute("aria-autocomplete", "list").unwrap();
    let results = append(&form.controls, "div", "");
    results.set_id("results");
    results.set_attribute("role", "listbox").unwrap();
    results.set_attribute("aria-label", tr("Befehle")).unwrap();
    let handler = Closure::<dyn Fn(KeyboardEvent)>::new(key);
    search.set_onkeydown(Some(handler.into_js_value().unchecked_ref()));
    form.execute(
        |_, action| {
            let target = if action.is_empty() {
                active().map(|b| b.value()).unwrap_or_default()
            } else {
                action
            };
            async move {
                if target.is_empty() {
                    return Err(tr("Keine Treffer").into());
                }
                Ok(Submitted::Finish(json!(target)))
            }
        },
        move |selected| {
            let target = selected.as_str().unwrap_or_default();
            run(target.into())
        },
    );
    let update = move |data: &Value| {
        let list = entries(data, &actions);
        render(&list);
        let refresh = Closure::<dyn Fn()>::new(move || render(&list));
        input().set_oninput(Some(refresh.into_js_value().unchecked_ref()));
    };
    update(&Value::Null);
    let _ = search.focus();
    if !include_chats {
        return;
    }
    element("feedback").set_text_content(Some(tr("Suche …")));
    crate::watch::subscribe(
        "conversationDirectory",
        json!({}),
        move |result| {
            update(&result["data"]);
            element("problem").set_text_content(result["errors"][0]["message"].as_str());
        },
        || {},
    );
}
