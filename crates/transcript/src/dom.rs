//! Shared, text-only DOM controls for the live workspace and offline documents.
use crate::patch::Coordinates;
use serde_json::Value;
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{Element, HtmlButtonElement};

pub fn append(parent: &Element, tag: &str, text: &str) -> Element {
    let child = parent
        .owner_document()
        .unwrap()
        .create_element(tag)
        .unwrap();
    child.set_text_content(Some(text));
    parent.append_child(&child).unwrap();
    child
}

pub fn text<'a>(item: &'a Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or_default()
}

pub fn rows<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data[key].as_array().map_or(&[], Vec::as_slice)
}
pub fn section(parent: &Element, title: &str, open: bool) -> Element {
    let group = append(parent, "details", "");
    append(&group, "summary", title)
        .set_attribute("role", "button")
        .unwrap();
    if open {
        let _ = group.set_attribute("open", "");
    }
    group
}

pub fn block(parent: &Element, label: &str, value: &str) {
    if value.is_empty() {
        return;
    }
    if !label.is_empty() {
        append(parent, "h2", label);
    }
    append(parent, "pre", value);
}

// Preserve line numbers across pages. No markup supplied by a tool is
// ever interpreted as HTML.
fn page(parent: &Element, patch: Rc<str>, mut start: usize, mut cursor: Coordinates) {
    for line in patch[start..].split_inclusive('\n').take(80) {
        let (class, number) = cursor.line(line);
        let row = append(parent, "span", line);
        row.set_class_name(class);
        let _ = row.set_attribute("data-lines", &number);
        start += line.len();
    }
    if start == patch.len() {
        return;
    }
    let more: HtmlButtonElement = append(parent, "button", "Weitere Zeilen").unchecked_into();
    more.set_type("button");
    let action = Closure::once_into_js(move |event: web_sys::Event| {
        let button: Element = event.current_target().unwrap().unchecked_into();
        if let Some(parent) = button.parent_element() {
            button.remove();
            page(&parent, patch, start, cursor);
        }
    });
    more.set_onclick(Some(action.unchecked_ref()));
}

pub fn diff(parent: &Element, change: &Value) {
    let title = format!(
        "{}   +{}  −{}",
        text(change, "path"),
        change["added"],
        change["removed"]
    );
    let group = section(parent, &title, true);
    let note = match text(change, "notice") {
        "binary" => "Binärdatei ohne Textvergleich",
        "too_large" => "Datei zu groß für einen Textvergleich",
        "unavailable" => "Vorherige Version nicht verfügbar",
        "directory" => "Verzeichnis entfernt",
        "worktree_truncated" => "Änderungen werden gekürzt angezeigt",
        "" if change["truncated"] == true => "Änderungen werden gekürzt angezeigt",
        other => other,
    };
    if !note.is_empty() {
        append(&group, "p", note);
    }
    let patch = text(change, "patch");
    if !patch.is_empty() {
        let pre = append(&group, "pre", "");
        pre.set_class_name("patch");
        page(&pre, Rc::from(patch), 0, Coordinates::default());
    }
}

pub fn activity(body: &Element, entry: &Value, open: bool) {
    let group = section(body, text(entry, "name"), open);
    let why = text(entry, "justification");
    if !why.is_empty() {
        append(&group, "p", why);
    }
    block(&group, "Argumente", text(entry, "arguments"));
    block(&group, "Ausgabe", text(entry, "content"));
}
