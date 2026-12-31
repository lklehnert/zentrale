//! Assistant diagrams are either sanitized SVG or a bounded TikZ picture.
//! TikZ is interpreted only by the isolated browser worker.
use pulldown_cmark::{Event, Options, Tag};
use roxmltree::{Document, Node, ParsingOptions};
use std::{borrow::Cow, fmt::Write as _, rc::Rc};

const MARKER: &str = "<!-- zentrale-visual v1";
const NAMESPACE: &str = "http://www.w3.org/2000/svg";
const MAX_BYTES: usize = 32 * 1024;
const MAX_NODES: u32 = 768;
const MAX_DEPTH: usize = 16;

#[derive(Clone, Debug)]
pub struct Visual {
    pub title: Rc<str>,
    pub description: Rc<str>,
    pub drawing: Drawing,
}

#[derive(Clone, Debug)]
pub enum Drawing {
    Svg(Svg),
    Tikz(Rc<str>),
}

#[derive(Clone, Debug)]
pub struct Svg {
    body: Rc<str>,
    presentation: Rc<str>,
    view_box: [f32; 4],
}

/// Recognize a block header, including the unfinished header in a live stream.
pub(crate) fn comment(source: &str) -> Option<&str> {
    let (header, rest) = source.split_once('\n').unwrap_or((source, ""));
    let header = header.trim();
    (header == MARKER
        || header.starts_with("<!-- zentrale-visual ")
        || (rest.is_empty() && header.starts_with("<!--") && MARKER.starts_with(header)))
    .then_some(if header == MARKER { rest } else { "" })
}

/// Keep embedded XML comments from ending the Markdown wrapper. Mask their
/// closing delimiters only in the parser input, leaving source offsets intact.
pub(crate) fn protect_comments(input: &str) -> Cow<'_, str> {
    if !input.contains(MARKER) {
        return Cow::Borrowed(input);
    }
    let mut masked = None;
    let mut end = 0;
    for (event, range) in crate::markdown::parser(input, Options::empty()).into_offset_iter() {
        if range.start < end || !matches!(event, Event::Start(Tag::HtmlBlock)) {
            continue;
        }
        let Some((header, _)) = input[range.clone()].split_once('\n') else {
            continue;
        };
        if header.trim() != MARKER {
            continue;
        }
        let body = range.start + header.len() + 1;
        let bytes = &input.as_bytes()[body..];
        end = input.len();
        let mut depth = 0;
        for (i, token) in bytes.windows(3).enumerate() {
            if token == b"<!-" && bytes.get(i + 3) == Some(&b'-') {
                depth += 1;
            } else if token == b"-->" {
                if depth == 0 {
                    end = body + i + 3;
                    break;
                }
                depth -= 1;
                masked.get_or_insert_with(|| input.as_bytes().to_vec())[body + i] = b' ';
            }
        }
    }
    masked.map_or(Cow::Borrowed(input), |bytes| {
        Cow::Owned(String::from_utf8(bytes).unwrap())
    })
}

impl Visual {
    pub(crate) fn parse(comment: &str) -> Option<Self> {
        let (source, end) = comment.trim_end().rsplit_once('\n')?;
        if end.trim() != "-->" || source.len() > MAX_BYTES {
            return None;
        }
        let source = source.trim();
        if source.starts_with('%') || source.starts_with(r"\begin{tikzpicture}") {
            return Self::tikz(source);
        }
        let doc = Document::parse_with_options(
            source,
            ParsingOptions {
                nodes_limit: MAX_NODES,
                ..Default::default()
            },
        )
        .ok()?;
        let root = doc.root_element();
        if !root.has_tag_name("svg") || !svg_namespace(root) {
            return None;
        }
        let dimensions = root.attribute("viewBox")?;
        let mut values = dimensions
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|v| !v.is_empty());
        let view_box = std::array::from_fn(|_| {
            values
                .next()
                .and_then(|v| v.parse::<f32>().ok())
                .unwrap_or(f32::NAN)
        });
        let [x, y, width, height] = view_box;
        if values.next().is_some()
            || ![x, y].iter().all(|n| n.abs() <= 4000.)
            || ![width, height].iter().all(|n| (1. ..=4000.).contains(n))
            || !(0.1..=16.).contains(&(width / height))
        {
            return None;
        }
        let mut presentation = String::new();
        attributes(root, &mut presentation)?;
        let mut body = String::new();
        let mut title = "";
        let mut description = "";
        for node in root.children() {
            match node.tag_name().name() {
                "title" => title = label(node)?,
                "desc" => description = label(node)?,
                _ => serialize(node, &mut body, 1)?,
            }
        }
        if body.is_empty() {
            return None;
        }
        Some(Self {
            drawing: Drawing::Svg(Svg {
                body: body.into(),
                presentation: presentation.into(),
                view_box,
            }),
            title: title.into(),
            description: description.into(),
        })
    }

    fn tikz(source: &str) -> Option<Self> {
        let mut picture = source;
        let mut caption = || {
            let (line, rest) = picture.strip_prefix('%')?.split_once('\n')?;
            picture = rest.trim_start();
            Some(line.trim())
        };
        let title = caption().filter(|s| !s.is_empty()).unwrap_or("TikZ");
        let description = caption().unwrap_or_default();
        let body = picture
            .strip_prefix(r"\begin{tikzpicture}")?
            .strip_suffix(r"\end{tikzpicture}")?;
        if body.trim().is_empty()
            || body.contains(r"\begin{tikzpicture}")
            || body.contains(r"\end{tikzpicture}")
            || title.len() > 512
            || description.len() > 2048
        {
            return None;
        }
        Some(Self {
            title: title.into(),
            description: description.into(),
            drawing: Drawing::Tikz(picture.into()),
        })
    }

    pub fn label(&self) -> String {
        if self.title.is_empty() {
            self.description.to_string()
        } else if self.description.is_empty() || self.description == self.title {
            self.title.to_string()
        } else {
            format!("{}. {}", self.title, self.description)
        }
    }
}

impl Svg {
    pub fn aspect_ratio(&self) -> f32 {
        self.view_box[2] / self.view_box[3]
    }

    pub fn svg(&self, ink: u32) -> String {
        let [x, y, width, height] = self.view_box;
        format!(
            r##"<svg xmlns="{NAMESPACE}" viewBox="{x} {y} {width} {height}" color="#{ink:06x}" fill="currentColor" font-family="sans-serif"><g{}>{}</g></svg>"##,
            self.presentation, self.body
        )
    }
}

fn svg_namespace(node: Node<'_, '_>) -> bool {
    matches!(node.tag_name().namespace(), None | Some(NAMESPACE))
}

fn label<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    if !svg_namespace(node) || node.attributes().len() != 0 || node.children().any(|n| !n.is_text())
    {
        return None;
    }
    Some(node.text().unwrap_or_default().trim())
}

fn serialize(node: Node<'_, '_>, out: &mut String, depth: usize) -> Option<()> {
    if node.is_comment() {
        return Some(());
    }
    if node.is_text() {
        if node
            .parent()
            .is_some_and(|p| matches!(p.tag_name().name(), "text" | "tspan"))
        {
            escape(out, node.text()?);
        }
        return Some(());
    }
    let tag = node.tag_name().name();
    let parent = node.parent_element()?.tag_name().name();
    if depth > MAX_DEPTH
        || !node.is_element()
        || !svg_namespace(node)
        || !match (parent, tag) {
            ("svg", "defs") | ("defs", "marker") => true,
            ("defs", _) => false,
            (
                _,
                "g" | "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon"
                | "text" | "tspan",
            ) => true,
            _ => false,
        }
    {
        return None;
    }
    write!(out, "<{tag}").unwrap();
    attributes(node, out)?;
    out.push('>');
    for child in node.children() {
        serialize(child, out, depth + 1)?;
    }
    write!(out, "</{tag}>").unwrap();
    Some(())
}

fn attributes(node: Node<'_, '_>, out: &mut String) -> Option<()> {
    for attr in node.attributes() {
        let (name, value) = (attr.name(), attr.value());
        if node.tag_name().name() == "svg"
            && attr.namespace().is_none()
            && matches!(name, "viewBox" | "width" | "height" | "version")
        {
            continue;
        }
        if attr.namespace().is_some() || !allowed(node, name, value) {
            return None;
        }
        write!(out, " {name}=\"").unwrap();
        escape(out, value);
        out.push('"');
    }
    Some(())
}

fn marker_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
}

fn local_marker(node: Node<'_, '_>, value: &str) -> bool {
    let Some(id) = value
        .strip_prefix("url(#")
        .and_then(|v| v.strip_suffix(')'))
    else {
        return false;
    };
    marker_id(id)
        && matches!(
            node.tag_name().name(),
            "line" | "path" | "polyline" | "polygon"
        )
        && !node.ancestors().any(|parent| parent.has_tag_name("defs"))
        && node
            .document()
            .root_element()
            .children()
            .filter(|child| child.has_tag_name("defs"))
            .flat_map(|defs| defs.children())
            .any(|marker| marker.has_tag_name("marker") && marker.attribute("id") == Some(id))
}

fn allowed(node: Node<'_, '_>, name: &str, value: &str) -> bool {
    let value = value.trim();
    if node.has_tag_name("marker") {
        match name {
            "id" => return marker_id(value),
            "refX" | "refY" | "markerWidth" | "markerHeight" => {
                return value.parse::<f32>().is_ok_and(|n| n.abs() <= 4000.);
            }
            "orient" => {
                return matches!(value, "auto" | "auto-start-reverse")
                    || value.parse::<f32>().is_ok_and(|n| n.abs() <= 360.);
            }
            "markerUnits" => return matches!(value, "strokeWidth" | "userSpaceOnUse"),
            "viewBox" => {
                let values = value
                    .split(|c: char| c.is_ascii_whitespace() || c == ',')
                    .filter(|v| !v.is_empty());
                return values.clone().count() == 4
                    && values.enumerate().all(|(i, v)| {
                        v.parse::<f32>()
                            .is_ok_and(|n| n.abs() <= 4000. && (i < 2 || n > 0.))
                    });
            }
            _ => {}
        }
    }
    match name {
        "marker-start" | "marker-mid" | "marker-end" => local_marker(node, value),
        "x" | "y" | "x1" | "y1" | "x2" | "y2" | "dx" | "dy" | "cx" | "cy" | "r" | "rx" | "ry"
        | "width" | "height" | "stroke-width" | "font-size" | "opacity" | "fill-opacity"
        | "stroke-opacity" => value
            .strip_suffix("px")
            .unwrap_or(value)
            .parse::<f32>()
            .is_ok_and(|n| n.abs() <= 8000.),
        "fill" | "stroke" | "color" => {
            if let Some(hex) = value.strip_prefix('#') {
                matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|c| c.is_ascii_hexdigit())
            } else {
                !value.is_empty()
                    && value.len() <= 24
                    && value.bytes().all(|c| c.is_ascii_alphabetic())
            }
        }
        "d" | "points" | "stroke-dasharray" => value.bytes().all(|c| {
            c.is_ascii_digit()
                || c.is_ascii_whitespace()
                || b".,+-eEMmLlHhVvCcSsQqTtAaZz".contains(&c)
        }),
        "text-anchor" => matches!(value, "start" | "middle" | "end"),
        "dominant-baseline" => matches!(
            value,
            "auto" | "middle" | "central" | "hanging" | "alphabetic"
        ),
        "font-weight" => matches!(value, "normal" | "bold" | "400" | "500" | "600" | "700"),
        "font-family" => {
            value.len() <= 80
                && value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b" ,-'\"".contains(&c))
        }
        "transform" => value.strip_suffix(')').is_some_and(|transforms| {
            transforms.split(')').all(|part| {
                let Some((kind, args)) = part
                    .trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',')
                    .split_once('(')
                else {
                    return false;
                };
                let mut values = args
                    .split(|c: char| c.is_ascii_whitespace() || c == ',')
                    .filter(|v| !v.is_empty());
                let count = values.clone().count();
                matches!(
                    (kind.trim(), count),
                    ("translate" | "scale", 1 | 2) | ("rotate", 1 | 3) | ("matrix", 6)
                ) && values.all(|v| v.parse::<f32>().is_ok_and(|n| n.abs() <= 8000.))
            })
        }),
        "stroke-linecap" => matches!(value, "butt" | "round" | "square"),
        "stroke-linejoin" => matches!(value, "miter" | "round" | "bevel"),
        "fill-rule" => matches!(value, "nonzero" | "evenodd"),
        _ => false,
    }
}

fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}
