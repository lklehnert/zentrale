//! Render text and styles only. Never hand chat content to the HTML parser,
//! embed a remote image or fetch the target of a link while rendering.
use pulldown_cmark::{CodeBlockKind, Event::*, Options, Parser, Tag, TagEnd};
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub strong: bool,
    pub emphasis: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<std::rc::Rc<str>>,
}

#[derive(Default, Debug)]
pub struct Block {
    pub text: String,
    pub spans: Vec<(Range<usize>, Style)>,
    pub indent: usize,
    pub heading: u8,
    pub quote: bool,
    pub code: Option<String>,
    pub rule: bool,
    pub cells: Vec<Block>,
}

impl Block {
    fn push(&mut self, value: &str, style: &Style) {
        let start = self.text.len();
        self.text.push_str(value);
        if !value.is_empty() && *style != Style::default() {
            self.spans.push((start..self.text.len(), style.clone()));
        }
    }

    fn flush(&mut self, blocks: &mut Vec<Block>) {
        if self.rule || !self.text.is_empty() || !self.cells.is_empty() {
            blocks.push(std::mem::take(self));
        } else {
            *self = Self::default();
        }
    }
}

fn web_link(url: &str) -> Option<String> {
    let host = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?
        .split(['/', '?', '#'])
        .next()?;
    (!host.is_empty()
        && !host.contains('@')
        && !url.contains('\\')
        && !url.chars().any(|c| c.is_control() || c.is_whitespace()))
    .then(|| url.to_owned())
}

pub(crate) fn parser(input: &str, extra: Options) -> Parser<'_> {
    Parser::new_ext(
        input,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | extra,
    )
}

// CommonMark handles explicit links. Keep bare addresses clickable in prose
// without linking text in code, literal HTML or an existing link label.
pub(crate) fn addresses(text: &str, mut emit: impl FnMut(&str, Option<String>)) {
    let mut offset = 0;
    let mut start = 0;
    for part in text.split_inclusive(char::is_whitespace) {
        let word = part
            .trim_end()
            .trim_start_matches(['(', '[', '{'])
            .trim_end_matches(['.', ',', ';', ':', '!', '?', ']', '}']);
        let word = if word.ends_with(')') && word.matches(')').count() > word.matches('(').count() {
            &word[..word.len() - 1]
        } else {
            word
        };
        let url = if word.starts_with("www.") && word[4..].contains('.') {
            web_link(&format!("https://{word}"))
        } else if let Some((user, domain)) = word.split_once('@')
            && !user.is_empty()
            && user
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".+-_".contains(&c))
            && domain.contains('.')
            && domain
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
        {
            Some(format!("mailto:{word}"))
        } else {
            web_link(word)
        };
        if url.is_some() {
            let at = start + part.len() - part.trim_start_matches(['(', '[', '{']).len();
            if offset < at {
                emit(&text[offset..at], None);
            }
            emit(word, url);
            offset = at + word.len();
        }
        start += part.len();
    }
    if offset < text.len() {
        emit(&text[offset..], None);
    }
}

pub fn parse(input: &str) -> Vec<Block> {
    parse_links(input, |_| None)
}

pub(crate) fn parse_links(input: &str, local: impl Fn(&str) -> Option<String>) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut current = Block::default();
    let mut table = Block::default();
    let mut lists = Vec::new();
    let mut quotes = 0usize;
    let mut style = Style::default();
    let mut styles = Vec::new();
    for event in parser(input, Options::empty()) {
        current.indent = lists.len().saturating_sub(1).min(6);
        current.quote = quotes > 0;
        match event {
            Start(Tag::Heading { level, .. }) => current.heading = level as u8,
            Start(Tag::BlockQuote(_)) => quotes += 1,
            End(TagEnd::BlockQuote(_)) => quotes = quotes.saturating_sub(1),
            Start(Tag::List(start)) => {
                current.flush(&mut blocks);
                lists.push(start);
            }
            End(TagEnd::List(_)) => {
                lists.pop();
            }
            Start(Tag::Item) => {
                if let Some(Some(n)) = lists.last_mut() {
                    current.text.push_str(&format!("{n}. "));
                    *n = n.saturating_add(1)
                } else {
                    current.text.push_str("• ")
                }
            }
            Start(Tag::CodeBlock(kind)) => {
                current.flush(&mut blocks);
                current.code = Some(match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                });
            }
            Start(Tag::TableHead) => style.strong = true,
            End(TagEnd::TableCell) => table.cells.push(std::mem::take(&mut current)),
            End(TagEnd::TableHead | TagEnd::TableRow) => {
                table.flush(&mut blocks);
                style.strong = false;
            }
            Start(
                tag @ (Tag::Strong
                | Tag::Emphasis
                | Tag::Link { .. }
                | Tag::Image { .. }
                | Tag::Strikethrough),
            ) => {
                styles.push(style.clone());
                match tag {
                    Tag::Strong => style.strong = true,
                    Tag::Emphasis => style.emphasis = true,
                    Tag::Strikethrough => style.strike = true,
                    Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                        style.link = web_link(&dest_url)
                            .or_else(|| local(&dest_url))
                            .map(Into::into)
                    }
                    _ => {}
                }
            }
            End(
                TagEnd::Strong
                | TagEnd::Emphasis
                | TagEnd::Link
                | TagEnd::Image
                | TagEnd::Strikethrough,
            ) => style = styles.pop().unwrap_or_default(),
            Text(ref text)
                if current.code.is_none()
                    && style.link.is_none()
                    && (text.contains("://") || text.contains("www.")) =>
            {
                addresses(text, |part, url| {
                    let mut span = style.clone();
                    span.link = url.filter(|u| !u.starts_with("mailto:")).map(Into::into);
                    current.push(part, &span)
                })
            }
            Text(text) | InlineHtml(text) | Html(text) => current.push(&text, &style),
            Code(text) => current.push(
                &text,
                &Style {
                    code: true,
                    ..style.clone()
                },
            ),
            SoftBreak | HardBreak => current.text.push('\n'),
            TaskListMarker(done) => current.text.push_str(if done { "☑ " } else { "☐ " }),
            Rule => {
                current.rule = true;
                current.flush(&mut blocks);
            }
            End(
                TagEnd::Paragraph
                | TagEnd::Item
                | TagEnd::Heading(_)
                | TagEnd::CodeBlock
                | TagEnd::HtmlBlock,
            ) => current.flush(&mut blocks),
            _ => {}
        }
    }
    current.flush(&mut blocks);
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn styled_ranges_are_utf8_and_never_overlap() {
        let doc = parse(
            "## Größe\n\nEin [**schönes** Bild](https://example.org/a) und \x60ü\x60.\n\n> Hallo\n\n3. drei\n4. vier\n\n\x60\x60\x60rust\nlet a = 1;",
        );
        assert_eq!(doc[0].heading, 2);
        let b = &doc[1];
        assert_eq!(b.text, "Ein schönes Bild und ü.");
        assert_eq!(&b.text[b.spans[0].0.clone()], "schönes");
        assert!(b.spans[0].1.strong && b.spans[0].1.link.is_some());
        assert!(b.spans.last().unwrap().1.code);
        assert!(b.spans.windows(2).all(|s| s[0].0.end <= s[1].0.start));
        assert!(doc[2].quote);
        assert_eq!(doc[4].text, "4. vier");
        assert_eq!(doc[5].code.as_deref(), Some("rust"));
        assert_eq!(doc[5].text, "let a = 1;");
    }

    #[test]
    fn tables_and_untrusted_content_stay_text() {
        let doc = parse(
            "| A | B |\n|---|---|\n| 3 | 4 |\n\n[x](javascript:alert(1)) ![image](data:text/html,test) <b>safe</b>",
        );
        assert_eq!(doc[0].cells[1].text, "B");
        assert_eq!(doc[1].cells[0].text, "3");
        assert_eq!(doc[2].text, "x image <b>safe</b>");
        assert!(doc[2].spans.is_empty());
        for url in [
            "https://a@b",
            "file:///test",
            "//bad",
            "https:///bad",
            "https://a\\b",
            "https://a\nb",
        ] {
            assert!(web_link(url).is_none());
        }
    }
}
