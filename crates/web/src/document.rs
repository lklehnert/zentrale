//! Render only the parser's structural vocabulary. Source HTML is text.
//! The caller supplies code, formula and link controls.
use crate::{appearance::label, forms::append};
use wasm_bindgen::prelude::*;
use web_sys::{Element, HtmlButtonElement};
use zentrale_transcript::markup::tokens;

type Tokens = std::vec::IntoIter<(&'static str, String, bool)>;
pub enum Widget<'a> {
    Link(&'a str, Element),
    Code(&'a str, String),
    Math(&'a str),
}

fn text(parent: &Element, s: &str) {
    let node = parent.owner_document().unwrap().create_text_node(s);
    parent.append_child(&node).unwrap();
}

fn reference(parent: &Element, id: String) {
    let sup = append(parent, "sup", "");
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
    widget: &'a dyn Fn(&Element, Widget),
}

impl Renderer<'_> {
    fn link(&self, parent: &Element, href: &str, image: bool, children: Element) {
        if !children.has_child_nodes() {
            children.set_text_content(Some(if image { label("Bild öffnen") } else { href }));
        }
        if href.contains('\\') || href.chars().any(char::is_control) {
            children.set_class_name("inactive-link");
            parent.append_child(&children).unwrap();
            return;
        }
        (self.widget)(&append(parent, "span", ""), Widget::Link(href, children));
    }

    fn body(&self, host: &Element, tokens: &mut Tokens, root: bool) {
        while let Some((tag, value, _)) = tokens.next() {
            if tag == "/" {
                return;
            }
            if root && host.has_child_nodes() {
                text(host, "\n")
            }
            let parent = host;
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
                    reference(parent, value);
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

pub fn render(host: &Element, content: &str, widget: impl Fn(&Element, Widget)) {
    host.set_text_content(None);
    host.class_list().add_1("z-prose").unwrap();
    let body = tokens(content, false, 0);
    Renderer { widget: &widget }.body(host, &mut body.into_iter(), true)
}
