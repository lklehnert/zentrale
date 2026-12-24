use super::Row;
use crate::forms::append;
use wasm_bindgen::JsCast;
use web_sys::{Element, Node};

impl Row {
    pub(super) fn expandable(&self) -> bool {
        self.kind == super::Kind::Item
            && !self.title.is_empty()
            && (!self.desc.is_empty() || self.node.is_some())
    }
    pub(super) fn detail(&self, parent: &Element) {
        if let Some(node) = &self.node {
            render(parent, node, 0);
        } else if !self.desc.is_empty() {
            append(parent, "div", &self.desc).set_class_name("gaeb-text");
        }
    }
}

// Rebuild a small allow-list. No source attributes, CSS, URLs, markup
// or event handlers are copied to the application document.
fn render(parent: &Element, node: &Node, depth: u8) {
    if matches!(node.node_type(), Node::TEXT_NODE | Node::CDATA_SECTION_NODE) {
        if let Some(text) = node.node_value() {
            let _ = parent.append_child(&parent.owner_document().unwrap().create_text_node(&text));
        }
        return;
    }
    let Some(el) = node.dyn_ref::<Element>().filter(|_| depth <= 40) else {
        return;
    };
    let tag = el.local_name().to_ascii_lowercase();
    let target = match tag.as_str() {
        "style" | "script" | "object" | "attachment" | "iframe" => return,
        "image" => {
            let attr = |name| el.get_attribute(name).unwrap_or_default();
            let mime = attr("Type").to_ascii_lowercase();
            if !matches!(
                mime.as_str(),
                "image/png" | "image/jpeg" | "image/webp" | "image/gif"
            ) || !attr("Encoding").eq_ignore_ascii_case("base64")
            {
                return;
            }
            let mut data = el.text_content().unwrap_or_default();
            data.retain(|c| !c.is_whitespace());
            let bytes = data.trim_end_matches('=');
            if bytes.is_empty()
                || data.len() > 14 * 1024 * 1024
                || data.len() - bytes.len() > 2
                || !bytes
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
            {
                return;
            }
            let img = append(parent, "img", "");
            for (name, value) in [
                ("alt", attr("Alt")),
                ("loading", "lazy".into()),
                ("decoding", "async".into()),
                ("src", format!("data:{mime};base64,{data}")),
            ] {
                let _ = img.set_attribute(name, &value);
            }
            return;
        }
        "p" | "br" | "ol" | "ul" | "li" | "thead" | "tbody" | "tr" | "th" | "td" | "sup"
        | "sub" | "u" => append(parent, &tag, ""),
        "table" => {
            let wrapper = append(parent, "div", "");
            wrapper.set_class_name("gaeb-text");
            append(&wrapper, "table", "")
        }
        "b" | "strong" => append(parent, "strong", ""),
        "em" | "i" => append(parent, "em", ""),
        "span" => {
            let span = append(parent, "span", "");
            let mut classes = String::new();
            for rule in el
                .get_attribute("style")
                .unwrap_or_default()
                .to_ascii_lowercase()
                .split(';')
            {
                let Some((key, value)) = rule.split_once(':') else {
                    continue;
                };
                classes.push_str(match (key.trim(), value.trim()) {
                    ("font-weight", "bold" | "600" | "700" | "800" | "900") => " gaeb-bold",
                    ("font-style", "italic") => " gaeb-italic",
                    ("text-decoration", "underline") => " gaeb-underline",
                    _ => "",
                });
            }
            span.set_class_name(&classes);
            span
        }
        _ => parent.clone(),
    };
    let children = el.child_nodes();
    for i in 0..children.length() {
        if let Some(child) = children.item(i) {
            render(&target, &child, depth + 1)
        }
    }
}
