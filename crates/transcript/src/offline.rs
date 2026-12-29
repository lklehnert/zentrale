//! Single-file transcript. All untrusted strings go through textContent.
//! Only archive entries can become downloads. Nothing is fetched on open.
use crate::{
    dom::*,
    markdown::{Alignment, Block, parse_answer_links},
};
use serde_json::Value;
use std::collections::HashMap;
use wasm_bindgen::prelude::*;
use web_sys::{Element, HtmlSelectElement};

struct Archive {
    data: Value,
    names: HashMap<String, String>,
    english: bool,
}

fn attr(node: &Element, name: &str, value: &str) {
    node.set_attribute(name, value).unwrap();
}

fn list_block(parent: &Element, b: &Block) -> Element {
    if b.list_depth == 0 {
        return parent.clone();
    }
    let node = append(parent, "div", "");
    node.set_class_name("markdown-list-block");
    attr(
        &node,
        "style",
        &format!("margin-left:{}em", b.list_depth - 1),
    );
    append(&node, "span", b.list_marker.as_deref().unwrap_or_default());
    node
}

impl Archive {
    fn label(&self, de: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { de }
    }

    fn file(&self, link: &str) -> Option<(&str, &str)> {
        let path = link.split('?').next()?;
        let name = self.names.get(path)?;
        let (owner, id) = path.strip_prefix("/attachments/")?.split_once('/')?;
        Some((name, self.data["attachments"][owner][id].as_str()?))
    }

    fn link(&self, parent: &Element, url: &str, caption: &str) {
        if let Some((name, data)) = self.file(url) {
            let link = append(parent, "a", caption);
            attr(&link, "download", name);
            attr(
                &link,
                "href",
                &format!("data:application/octet-stream;base64,{data}"),
            );
        } else if url.starts_with("https://") || url.starts_with("http://") {
            let link = append(parent, "a", caption);
            attr(&link, "href", url);
            attr(&link, "target", "_blank");
            attr(&link, "rel", "noopener noreferrer");
        } else {
            append(parent, "span", caption);
        }
    }

    fn inline(&self, node: &Element, b: &Block) {
        let mut start = 0;
        for (range, s) in &b.spans {
            if start < range.start {
                append(node, "span", &b.text[start..range.start]);
            }
            let mut part = node.clone();
            for (enabled, tag) in [
                (s.code, "code"),
                (s.strong, "strong"),
                (s.emphasis, "em"),
                (s.strike, "s"),
            ] {
                if enabled {
                    part = append(&part, tag, "")
                }
            }
            let value = &b.text[range.clone()];
            if let Some(url) = s.link.as_ref() {
                self.link(&part, url, value)
            } else {
                append(&part, "span", value);
            }
            start = range.end;
        }
        if start < b.text.len() {
            append(node, "span", &b.text[start..]);
        }
    }

    fn markdown(&self, parent: &Element, content: &str) {
        for b in parse_answer_links(content, |url| self.file(url).map(|_| url.to_owned())) {
            if let Some(visual) = &b.visual {
                let figure = append(&list_block(parent, &b), "figure", "");
                figure.set_class_name("markdown-visual");
                let image = append(&figure, "img", "");
                let label = if visual.description.is_empty() {
                    &visual.title
                } else {
                    &visual.description
                };
                attr(&image, "alt", label);
                let ink = if text(&self.data["preferences"], "theme") == "dark" {
                    0xeef7f3
                } else {
                    0x182924
                };
                let encoded = web_sys::js_sys::encode_uri_component(&visual.svg(ink));
                attr(
                    &image,
                    "src",
                    &format!("data:image/svg+xml,{}", String::from(encoded)),
                );
                if !visual.title.is_empty() {
                    append(&figure, "figcaption", &visual.title);
                }
                continue;
            }
            if let Some(table) = &b.table {
                let frame = append(&list_block(parent, &b), "div", "");
                frame.set_class_name("markdown-table");
                let element = append(&frame, "table", "");
                let header = append(&element, "thead", "");
                let body = append(&element, "tbody", "");
                for (i, cells) in table.lines().enumerate() {
                    let heading = i == 0 && !table.header.is_empty();
                    let row = append(if heading { &header } else { &body }, "tr", "");
                    for (column, cell) in cells.iter().enumerate() {
                        let node = append(&row, if heading { "th" } else { "td" }, "");
                        if heading {
                            attr(&node, "scope", "col");
                        }
                        match table.alignment(column) {
                            Alignment::Right => attr(&node, "class", "align-right"),
                            Alignment::Center => attr(&node, "class", "align-center"),
                            Alignment::None | Alignment::Left => {}
                        }
                        self.inline(&node, cell);
                    }
                }
                continue;
            }
            let tag = if b.rule {
                "hr"
            } else if b.code.is_some() {
                "pre"
            } else if b.quote {
                "blockquote"
            } else {
                match b.heading {
                    0 => "p",
                    1 => "h2",
                    2 => "h3",
                    _ => "h4",
                }
            };
            let node = append(&list_block(parent, &b), tag, "");
            self.inline(&node, &b);
        }
    }

    fn messages(&self, main: &Element, index: usize) {
        let thread = &self.data["threads"][index];
        main.set_text_content(None);
        if index > 0 {
            append(main, "h2", text(thread, "name"));
        }
        let goal = &thread["goal"];
        if !matches!(
            text(goal, "status"),
            "complete" | "cancelled" | "superseded"
        ) {
            block(main, self.label("Ziel", "Goal"), text(goal, "objective"));
        }
        let messages = rows(thread, "messages");
        if messages.is_empty() {
            append(
                main,
                "p",
                self.label("Noch keine Nachrichten.", "No messages yet."),
            );
        }
        let mut calls = HashMap::new();
        for m in messages {
            if let Ok(Value::Array(wire)) = serde_json::from_str(text(m, "wire")) {
                for item in wire.into_iter().filter(|w| w["type"] == "function_call") {
                    calls.insert(text(&item, "call_id").to_owned(), item);
                }
            }
            let article = append(main, "article", "");
            let content = text(m, "content");
            match text(m, "role") {
                "user" => {
                    article.set_class_name("user");
                    append(&article, "p", content);
                }
                "assistant" => self.markdown(&article, content),
                "tool" => {
                    let call = calls
                        .remove(text(m, "callId"))
                        .filter(|call| call["name"] == m["toolName"])
                        .or_else(|| {
                            let decoded = serde_json::from_str::<Value>(text(m, "wire")).ok()?;
                            (decoded["name"] == m["toolName"]).then_some(decoded)
                        });
                    tool_section(
                        &article,
                        text(m, "toolName"),
                        call.as_ref().unwrap_or(&Value::Null),
                        content,
                        false,
                        self.english,
                    );
                }
                role => block(&section(&article, role, false), "", content),
            }
            for item in rows(m, "activities") {
                activity(&article, item, false, self.english);
            }
            let changes = rows(m, "changes");
            if changes.is_empty() && m["change"].is_object() {
                diff(&article, &m["change"])
            }
            for change in changes {
                diff(&article, change)
            }
            for file in rows(m, "attachments") {
                let name = text(file, "name");
                let path = format!("/attachments/{}/{}", text(thread, "id"), text(file, "id"));
                let row = append(&article, "div", "");
                row.set_class_name("file");
                self.link(&row, &path, name);
                let mime = text(file, "mimeType");
                if matches!(
                    mime,
                    "image/png" | "image/jpeg" | "image/webp" | "image/gif" | "image/avif"
                ) && let Some((_, data)) = self.file(&path)
                {
                    let image = append(
                        &section(&row, self.label("Bild anzeigen", "Show image"), false),
                        "img",
                        "",
                    );
                    attr(&image, "alt", name);
                    attr(&image, "src", &format!("data:{mime};base64,{data}"));
                }
            }
            if self.data["preferences"]["showDiagnostics"] == true {
                block(
                    &section(&article, self.label("Diagnose", "Diagnostics"), false),
                    "",
                    text(m, "wire"),
                );
            }
            if article.child_element_count() == 0 {
                article.remove();
            }
        }
    }
}

#[wasm_bindgen]
pub fn render(source: &str) -> Result<(), JsValue> {
    let data: Value = serde_json::from_str(source).map_err(|_| "Invalid transcript")?;
    if data["version"] != 1 || !data["threads"][0].is_object() {
        return Err("Invalid transcript version".into());
    }
    let archive = Archive {
        names: rows(&data, "threads")
            .iter()
            .flat_map(|t| {
                let owner = text(t, "id");
                rows(t, "messages")
                    .iter()
                    .flat_map(|m| rows(m, "attachments"))
                    .map(move |a| {
                        (
                            format!("/attachments/{owner}/{}", text(a, "id")),
                            text(a, "name").to_owned(),
                        )
                    })
            })
            .collect(),
        english: data["preferences"]["locale"] == "en",
        data,
    };
    let document = web_sys::window().unwrap().document().unwrap();
    let html = document.document_element().unwrap();
    attr(&html, "lang", archive.label("de", "en"));
    html.set_class_name(if archive.data["preferences"]["theme"] == "dark" {
        "dark"
    } else {
        "light"
    });
    let header = document.query_selector("header")?.unwrap();
    let main = document.query_selector("main")?.unwrap();
    let threads = rows(&archive.data, "threads");
    let title = text(&threads[0], "name");
    document.set_title(&format!("{title} (Zentrale)"));
    append(&header, "small", "Zentrale (HTML-Export)");
    append(&header, "h1", title);
    let meta = [
        text(&archive.data, "projectName"),
        text(&archive.data, "exportedAt"),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(", ");
    append(&header, "small", &meta);
    archive.messages(&main, 0);
    if threads.len() > 1 {
        let label = append(
            &header,
            "label",
            archive.label("Thread auswählen", "Select thread"),
        );
        let select: HtmlSelectElement = append(&label, "select", "").unchecked_into();
        let mut depth = HashMap::new();
        for (index, t) in threads.iter().enumerate() {
            let indent = depth
                .get(text(t, "parentId"))
                .map_or(0, |n: &usize| (n + 1).min(16));
            depth.insert(text(t, "id"), indent);
            let name = format!("{}{}", "› ".repeat(indent), text(t, "name"));
            let option = append(&select, "option", &name);
            attr(&option, "value", &index.to_string());
        }
        let changed = Closure::<dyn Fn(web_sys::Event)>::new(move |event: web_sys::Event| {
            let index = event
                .target()
                .unwrap()
                .unchecked_into::<HtmlSelectElement>()
                .selected_index();
            if index >= 0 {
                archive.messages(&main, index as usize);
                web_sys::window().unwrap().scroll_to_with_x_and_y(0., 0.);
            }
        })
        .into_js_value();
        select.set_onchange(Some(changed.unchecked_ref()));
    }
    Ok(())
}
