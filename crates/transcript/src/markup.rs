//! Structural events for a browser that supplies its own widgets for tables,
//! TeX, previews, attachments and code. HTML is always ordinary text.
use crate::markdown::{addresses, parser};
use pulldown_cmark::{CodeBlockKind, Event::*, LinkType, Options, Tag, TagEnd};
use std::borrow::Cow;

type Token = (&'static str, String, bool);

// Use the parser's escape positions to recognize TeX delimiters outside
// inline code and fences. Equal-width markers preserve the source offsets.
// The renderer receives the original span including its delimiters.
fn latex(source: &str) -> Cow<'_, str> {
    let mut result = Cow::Borrowed(source);
    if !source.contains(r"\(") && !source.contains(r"\[") {
        return result;
    }
    let mut open = None;
    for (event, range) in parser(source, Options::ENABLE_MATH).into_offset_iter() {
        let start = range.start;
        if matches!(event, End(TagEnd::Paragraph | TagEnd::Item)) {
            open = None;
        }
        if !matches!(event, Text(_)) || start == 0 || source.as_bytes()[start - 1] != b'\\' {
            continue;
        }
        match source.as_bytes().get(start) {
            Some(b'(') => open = Some((start - 1, b')')),
            Some(b'[') => open = Some((start - 1, b']')),
            Some(c)
                if let Some((pos, close)) = open
                    && *c == close
                    && start > pos + 3
                    && start - pos <= 8195 =>
            {
                if close != b')' || !source[pos..start].contains('\n') {
                    let s = result.to_mut();
                    s.replace_range(pos..pos + 2, "$$");
                    s.replace_range(start - 1..start + 1, "$$");
                }
                open = None;
            }
            _ => (),
        }
    }
    result
}

pub fn tokens(source: &str, math: bool, line: usize) -> Vec<Token> {
    let prepared = if math {
        latex(source)
    } else {
        Cow::Borrowed(source)
    };
    let mut mark = match line {
        0 => None,
        1 => Some(0),
        n => source.match_indices('\n').nth(n - 2).map(|(i, _)| i + 1),
    };
    let mut output = Vec::new();
    let mut depth = 0;
    let mut header = false;
    let mut options = Options::ENABLE_FOOTNOTES;
    options.set(Options::ENABLE_MATH, math);
    let mut literal = 0;
    for (event, range) in parser(&prepared, options).into_offset_iter() {
        match event {
            Start(Tag::CodeBlock(_) | Tag::Image { .. } | Tag::Link { .. }) => literal += 1,
            End(TagEnd::CodeBlock | TagEnd::Image | TagEnd::Link) => literal -= 1,
            Text(ref s)
                if literal == 0 && (s.contains("://") || s.contains("www.") || s.contains('@')) =>
            {
                addresses(s, |part, url| {
                    if let Some(url) = url {
                        output.extend([
                            ("a", url, false),
                            ("text", part.to_owned(), false),
                            ("/", String::new(), false),
                        ]);
                    } else {
                        output.push(("text", part.to_owned(), false));
                    }
                });
                continue;
            }
            _ => (),
        }
        let selected = depth == 0 && mark.is_some_and(|offset| offset < range.end);
        if selected {
            mark = None;
        }
        let mut value = String::new();
        let kind = match event {
            Start(tag) => {
                depth += 1;
                if depth > 128 {
                    return vec![("text", source.to_owned(), false)];
                }
                match tag {
                    Tag::Paragraph => "p",
                    Tag::Heading { level, .. } => {
                        value = level.to_string();
                        "heading"
                    }
                    Tag::Strong => "strong",
                    Tag::Emphasis => "em",
                    Tag::Strikethrough => "del",
                    Tag::List(None) => "ul",
                    Tag::List(Some(n)) => {
                        value = n.to_string();
                        "ol"
                    }
                    Tag::Item => "li",
                    Tag::BlockQuote(_) => "blockquote",
                    Tag::CodeBlock(kind) => {
                        if let CodeBlockKind::Fenced(lang) = kind {
                            value = lang.split_whitespace().next().unwrap_or("").into()
                        }
                        "pre"
                    }
                    Tag::Table(_) => "table",
                    Tag::TableHead => {
                        header = true;
                        "thead"
                    }
                    Tag::TableRow => "tr",
                    Tag::TableCell => {
                        if header {
                            "th"
                        } else {
                            "td"
                        }
                    }
                    Tag::Link {
                        link_type,
                        dest_url,
                        ..
                    } => {
                        value = if link_type == LinkType::Email {
                            format!("mailto:{dest_url}")
                        } else {
                            dest_url.into_string()
                        };
                        "a"
                    }
                    Tag::Image { dest_url, .. } => {
                        value = dest_url.into_string();
                        "img"
                    }
                    Tag::FootnoteDefinition(name) => {
                        value = name.into_string();
                        "footnote"
                    }
                    _ => "div",
                }
            }
            End(tag) => {
                if tag == TagEnd::TableHead {
                    header = false;
                }
                depth -= 1;
                "/"
            }
            Text(s) | Html(s) | InlineHtml(s) => {
                value = s.into_string();
                "text"
            }
            Code(s) => {
                value = s.into_string();
                "code"
            }
            InlineMath(_) | DisplayMath(_) => {
                value = source[range].to_owned();
                if value.len() <= 8196 { "math" } else { "text" }
            }
            TaskListMarker(checked) => {
                value = checked.to_string();
                "task"
            }
            FootnoteReference(name) => {
                value = name.into_string();
                "reference"
            }
            SoftBreak => {
                value = "\n".into();
                "text"
            }
            HardBreak => "br",
            Rule => "hr",
        };
        output.push((kind, value, selected));
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formulas_keep_their_source_and_ignore_code_prices_and_escapes() {
        let text = r"Über \(ä_1 < y\), $x^2$, $5 und $10.

\[
\frac{1}{2}
\]

$$
x^2
$$

`\(x_0\)`

```tex
$$x^2$$
```

\\(normal\\)";
        let actual: Vec<_> = tokens(text, true, 0)
            .into_iter()
            .filter(|t| t.0 == "math")
            .map(|t| t.1)
            .collect();
        assert_eq!(
            actual,
            [
                r"\(ä_1 < y\)",
                "$x^2$",
                "\\[\n\\frac{1}{2}\n\\]",
                "$$\nx^2\n$$"
            ]
        );
        assert!(tokens(text, false, 0).iter().all(|t| t.0 != "math"));
    }
    #[test]
    fn plain_links_leave_code_and_existing_labels_intact() {
        let src = "Über (https://a.org/test), www.b.org. mail@example.test \x60https://c.org\x60 [https://d.org](https://e.org)";
        let links: Vec<_> = tokens(src, false, 0)
            .into_iter()
            .filter(|t| t.0 == "a")
            .map(|t| t.1)
            .collect();
        assert_eq!(
            links,
            [
                "https://a.org/test",
                "https://www.b.org",
                "mailto:mail@example.test",
                "https://e.org"
            ]
        );
    }
    #[test]
    fn highlight_one_block_and_keep_raw_html_inert() {
        let events = tokens("ä\n\n* b\n* c\n\n<script>no()</script>", true, 4);
        assert_eq!(
            events
                .iter()
                .filter(|t| t.2)
                .map(|t| t.0)
                .collect::<Vec<_>>(),
            ["ul"]
        );
        assert!(
            events
                .iter()
                .any(|t| t.0 == "text" && t.1.contains("<script>"))
        );
    }
}
