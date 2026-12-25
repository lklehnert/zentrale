//! Render only the parser's structural vocabulary. Source HTML is text.
//! The caller supplies code, formula and authorized file controls.
use crate::{appearance::label, forms::append, workspace_link};
use wasm_bindgen::prelude::*;
use web_sys::{Element, HtmlButtonElement, js_sys::Function};
use zentrale_transcript::markup::tokens;

type Tokens = std::vec::IntoIter<(&'static str, String, bool)>;
pub type Location = (String, String, Option<u32>);

#[derive(Default, serde::Deserialize)]
#[serde(default)]
pub struct Document {
    pub group: String,
    pub agent: String,
    pub directory: String,
    pub document: String,
    pub line: Option<u32>,
    pub math: bool,
    pub preview: bool,
}

pub enum Widget<'a> {
    Link(&'a str, Option<Location>, Element),
    Code(&'a str, String),
    Math(&'a str),
}

fn text(parent: &Element, s: &str) {
    let node = parent.owner_document().unwrap().create_text_node(s);
    parent.append_child(&node).unwrap();
}

#[wasm_bindgen]
pub fn plain_text(host: &Element, content: &str, line: u32) {
    let Some(n) = line.checked_sub(1) else { return };
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let start = if n == 0 {
        0
    } else {
        let Some((at, _)) = normalized.match_indices('\n').nth(n as usize - 1) else {
            return;
        };
        at + 1
    };
    let selected = normalized[start..].split('\n').next().unwrap();
    host.set_text_content(Some(&normalized[..start]));
    append(host, "mark", selected)
        .set_attribute("data-line", &line.to_string())
        .unwrap();
    text(host, &normalized[start + selected.len()..]);
}

fn reference(parent: &Element, id: String, preview: bool) {
    let sup = append(parent, "sup", "");
    if preview {
        sup.set_text_content(Some(&id));
        return;
    }
    let button: HtmlButtonElement = append(&sup, "button", &id).unchecked_into();
    button.set_type("button");
    let click = Closure::<dyn Fn(web_sys::Event)>::new(move |e: web_sys::Event| {
        let target: Element = e.current_target().unwrap().unchecked_into();
        let Some(root) = target.closest(".z-prose").unwrap() else {
            return;
        };
        let notes = root.query_selector_all("aside[data-note]").unwrap();
        for index in 0..notes.length() {
            let note: Element = notes.get(index).unwrap().unchecked_into();
            if note.get_attribute("data-note").as_ref() == Some(&id) {
                note.scroll_into_view();
                return;
            }
        }
    });
    button.set_onclick(Some(click.into_js_value().unchecked_ref()));
}

struct Renderer<'a> {
    scope: &'a Document,
    widget: &'a dyn Fn(&Element, Widget),
}

impl Renderer<'_> {
    fn link(&self, parent: &Element, href: &str, image: bool, children: Element) {
        if !children.has_child_nodes() {
            children.set_text_content(Some(if image { label("Bild öffnen") } else { href }));
        }
        if self.scope.preview || href.contains('\\') || href.chars().any(char::is_control) {
            children.set_class_name("inactive-link");
            parent.append_child(&children).unwrap();
            return;
        }
        let s = self.scope;
        let file = workspace_link::location(href, &s.group, &s.agent, &s.directory, &s.document);
        if image
            && !s.document.is_empty()
            && let Some((_, url, _)) = &file
        {
            let item = append(parent, "img", "");
            item.set_attribute("loading", "lazy").unwrap();
            item.set_attribute("decoding", "async").unwrap();
            item.set_attribute("alt", &children.text_content().unwrap_or_default())
                .unwrap();
            item.set_attribute("src", &format!("{url}&preview=image"))
                .unwrap();
        } else {
            (self.widget)(
                &append(parent, "span", ""),
                Widget::Link(href, file, children),
            );
        }
    }

    fn body(&self, host: &Element, tokens: &mut Tokens, root: bool) {
        while let Some((tag, value, marked)) = tokens.next() {
            if tag == "/" {
                return;
            }
            if root && host.has_child_nodes() {
                text(host, "\n")
            }
            let mark;
            let parent = if marked {
                mark = append(host, "div", "");
                mark.set_attribute(
                    "data-line",
                    &self.scope.line.unwrap_or_default().to_string(),
                )
                .unwrap();
                &mark
            } else {
                host
            };
            let el = |tag| append(parent, tag, "");
            let nested = match tag {
                "text" => {
                    text(parent, &value);
                    continue;
                }
                "br" => {
                    el("br");
                    text(parent, "\n");
                    continue;
                }
                "hr" => {
                    el("hr");
                    continue;
                }
                "code" => {
                    append(parent, "code", &value);
                    continue;
                }
                "task" => {
                    let input = el("input");
                    input.set_attribute("type", "checkbox").unwrap();
                    input.set_attribute("disabled", "").unwrap();
                    if value == "true" {
                        input.set_attribute("checked", "").unwrap()
                    }
                    continue;
                }
                "reference" => {
                    reference(parent, value, self.scope.preview);
                    continue;
                }
                "math" => {
                    (self.widget)(&el("span"), Widget::Math(&value));
                    continue;
                }
                "pre" => {
                    let mut code = String::new();
                    for (tag, part, _) in tokens.by_ref() {
                        if tag == "/" {
                            break;
                        }
                        code.push_str(&part)
                    }
                    if code.ends_with('\n') {
                        code.pop();
                    }
                    (self.widget)(&el("div"), Widget::Code(&value, code));
                    continue;
                }
                "a" | "img" => {
                    let children = host
                        .owner_document()
                        .unwrap()
                        .create_element("span")
                        .unwrap();
                    self.body(&children, tokens, false);
                    self.link(parent, &value, tag == "img", children);
                    continue;
                }
                "footnote" => {
                    let aside = el("aside");
                    aside.set_attribute("data-note", &value).unwrap();
                    append(&aside, "sup", &value);
                    text(&aside, " ");
                    aside
                }
                "table" => {
                    let region = el("div");
                    region.set_attribute("role", "region").unwrap();
                    region
                        .set_attribute("aria-label", label("Tabelle aus der Agentenantwort"))
                        .unwrap();
                    region.set_attribute("tabindex", "0").unwrap();
                    let table = append(&region, "table", "");
                    self.body(&table, tokens, false);
                    continue;
                }
                "thead" => append(&el("thead"), "tr", ""),
                "tr" => {
                    let body = parent
                        .query_selector(":scope > tbody")
                        .unwrap()
                        .unwrap_or_else(|| el("tbody"));
                    append(&body, "tr", "")
                }
                "heading" => {
                    let head = el(if matches!(value.as_str(), "h1" | "h2") {
                        "h3"
                    } else {
                        "h4"
                    });
                    head.set_class_name(&value);
                    head
                }
                "ol" => {
                    let list = el("ol");
                    list.set_attribute("start", &value).unwrap();
                    list
                }
                _ => el(tag),
            };
            self.body(&nested, tokens, false);
        }
    }
}

impl Document {
    pub fn render(&self, host: &Element, content: &str, widget: impl Fn(&Element, Widget)) {
        host.set_text_content(None);
        host.class_list().add_1("z-prose").unwrap();
        let body = tokens(content, self.math, self.line.unwrap_or_default() as usize);
        Renderer {
            scope: self,
            widget: &widget,
        }
        .body(host, &mut body.into_iter(), true)
    }
}

// Only interactive controls cross the browser adapter. All structural markup
// stays in the same renderer as the GPUI document view.
#[wasm_bindgen]
pub fn render_document(
    host: Element,
    content: &str,
    options: &str,
    mount: Function,
) -> Result<(), JsValue> {
    let document: Document =
        serde_json::from_str(options).map_err(|_| "invalid document options")?;
    document.render(&host, content, |target, widget| {
        let (kind, value, child, location) = match widget {
            Widget::Math(value) => ("math", value, JsValue::NULL, JsValue::NULL),
            Widget::Code(lang, value) => ("code", lang, JsValue::from(value), JsValue::NULL),
            Widget::Link(href, file, children) => (
                "link",
                href,
                children.into(),
                file.map_or(JsValue::NULL, |(path, url, line)| {
                    serde_json::json!({"path":path,"url":url,"line":line})
                        .to_string()
                        .into()
                }),
            ),
        };
        let _ = mount.call5(
            &JsValue::NULL,
            target,
            &kind.into(),
            &value.into(),
            &child,
            &location,
        );
    });
    Ok(())
}
