//! Read a small formatting vocabulary as text runs and embedded raster images.
use base64ct::{Base64, Base64Unpadded, Encoding};
use roxmltree::Node;
use zentrale_transcript::markdown::{Block, Style, Table};

pub(super) enum Part {
    Text(Block),
    Image {
        alt: String,
        mime: &'static str,
        bytes: Vec<u8>,
    },
}

pub(super) fn collect(node: Node<'_, '_>) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut text = Block::default();
    visit(node, &Style::default(), &mut text, &mut parts, 0);
    flush(&mut text, &mut parts);
    parts
}

pub(super) fn plain(parts: &[Part]) -> String {
    parts
        .iter()
        .map(|part| match part {
            Part::Text(block) => block.table.as_ref().map_or_else(
                || block.text.trim().to_owned(),
                |table| {
                    table
                        .lines()
                        .map(|row| {
                            row.iter()
                                .map(|cell| cell.text.trim())
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                },
            ),
            Part::Image { alt, .. } => alt.clone(),
        })
        .filter(|text| !text.is_empty() && text != "…")
        .collect::<Vec<_>>()
        .join("\n")
}

fn flush(text: &mut Block, parts: &mut Vec<Part>) {
    if !text.text.trim().is_empty() {
        parts.push(Part::Text(std::mem::take(text)));
    }
}

fn line(text: &str, style: &Style, block: &mut Block) {
    for word in text.split_inclusive(char::is_whitespace) {
        let part = word.trim_end();
        block.push(part, style);
        if part.len() < word.len() && !block.text.is_empty() && !block.text.ends_with([' ', '\n']) {
            block.push(" ", style);
        }
    }
}

fn visit(
    node: Node<'_, '_>,
    inherited: &Style,
    text: &mut Block,
    parts: &mut Vec<Part>,
    depth: usize,
) {
    if depth > 40 {
        return;
    }
    if node.is_text() {
        line(node.text().unwrap_or_default(), inherited, text);
        return;
    }
    if !node.is_element() {
        return;
    }
    let tag = node.tag_name().name().to_ascii_lowercase();
    let mut style = inherited.clone();
    match tag.as_str() {
        "script" | "style" | "object" | "attachment" | "iframe" => return,
        "image" => {
            if let Some(image) = image(node) {
                flush(text, parts);
                parts.push(image);
            }
            return;
        }
        "br" => {
            text.push("\n", inherited);
            return;
        }
        "table" => {
            flush(text, parts);
            let rows = node.children().filter(Node::is_element).flat_map(|child| {
                if child.tag_name().name().eq_ignore_ascii_case("tr") {
                    vec![child]
                } else {
                    child
                        .children()
                        .filter(|n| {
                            n.is_element() && n.tag_name().name().eq_ignore_ascii_case("tr")
                        })
                        .collect()
                }
            });
            let mut table = Table::default();
            for row in rows {
                let mut table_row = Vec::new();
                for cell in row
                    .children()
                    .filter(|n| n.is_element() && matches!(n.tag_name().name(), "td" | "th"))
                {
                    let mut cell_block = Block::default();
                    let mut cell_parts = Vec::new();
                    let mut cell_text = Block::default();
                    visit(cell, &style, &mut cell_text, &mut cell_parts, depth + 1);
                    flush(&mut cell_text, &mut cell_parts);
                    for part in cell_parts {
                        if !cell_block.text.is_empty() {
                            cell_block.text.push('\n');
                        }
                        match part {
                            Part::Text(b) if b.table.is_none() => {
                                let start = cell_block.text.len();
                                cell_block.text.push_str(&b.text);
                                cell_block.spans.extend(
                                    b.spans
                                        .into_iter()
                                        .map(|(r, s)| (start + r.start..start + r.end, s)),
                                );
                            }
                            Part::Text(b) => cell_block.text.push_str(&plain(&[Part::Text(b)])),
                            Part::Image { alt, .. } => cell_block.text.push_str(&alt),
                        }
                    }
                    table_row.push(cell_block);
                }
                if !table_row.is_empty() {
                    table.rows.push(table_row);
                }
            }
            if !table.rows.is_empty() {
                parts.push(Part::Text(Block {
                    table: Some(table),
                    ..Default::default()
                }));
            }
            return;
        }
        "b" | "strong" | "th" => style.strong = true,
        "em" | "i" => style.emphasis = true,
        "u" => style.underline = true,
        "span" => {
            for rule in node
                .attribute("style")
                .unwrap_or_default()
                .to_ascii_lowercase()
                .split(';')
            {
                if let Some((key, value)) = rule.split_once(':') {
                    match (key.trim(), value.trim()) {
                        ("font-weight", "bold" | "600" | "700" | "800" | "900") => {
                            style.strong = true
                        }
                        ("font-style", "italic") => style.emphasis = true,
                        ("text-decoration", "underline") => style.underline = true,
                        _ => (),
                    }
                }
            }
        }
        _ => (),
    }
    let paragraph = matches!(tag.as_str(), "p" | "li" | "div");
    if paragraph {
        flush(text, parts);
        if tag == "li" {
            text.push("• ", &style);
        }
    }
    for child in node.children() {
        visit(child, &style, text, parts, depth + 1);
    }
    if paragraph {
        flush(text, parts);
    }
}

fn image(node: Node<'_, '_>) -> Option<Part> {
    let mime = match node.attribute("Type")?.to_ascii_lowercase().as_str() {
        "image/png" => "image/png",
        "image/jpeg" => "image/jpeg",
        "image/webp" => "image/webp",
        "image/gif" => "image/gif",
        _ => return None,
    };
    if !node.attribute("Encoding")?.eq_ignore_ascii_case("base64") {
        return None;
    }
    let data: String = node
        .children()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .flat_map(str::chars)
        .filter(|c| !c.is_whitespace())
        .take(14 * 1024 * 1024 + 1)
        .collect();
    if data.is_empty() || data.len() > 14 * 1024 * 1024 {
        return None;
    }
    let bytes = Base64::decode_vec(&data)
        .or_else(|_| Base64Unpadded::decode_vec(&data))
        .ok()?;
    Some(Part::Image {
        alt: node.attribute("Alt").unwrap_or_default().into(),
        mime,
        bytes,
    })
}
