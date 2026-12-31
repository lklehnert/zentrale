//! Render text and styles only. Never hand chat content to the HTML parser,
//! embed a remote image or fetch the target of a link while rendering.
use crate::visual;
use pulldown_cmark::{CodeBlockKind, Event::*, Options, Parser, Tag, TagEnd};
use std::{borrow::Cow, ops::Range};

pub use crate::visual::{Drawing, Svg, Visual};
pub use pulldown_cmark::Alignment;

#[derive(Clone, Debug, PartialEq)]
pub struct Formula {
    pub tex: std::rc::Rc<str>,
    pub display: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub strong: bool,
    pub emphasis: bool,
    pub strike: bool,
    pub underline: bool,
    pub code: bool,
    pub math: Option<Formula>,
    pub link: Option<std::rc::Rc<str>>,
    pub note: Option<std::rc::Rc<str>>,
}

#[derive(Default, Debug)]
pub struct Block {
    pub text: String,
    pub spans: Vec<(Range<usize>, Style)>,
    pub list_depth: usize,
    pub list_marker: Option<String>,
    pub heading: u8,
    pub quote: bool,
    pub code: Option<String>,
    pub rule: bool,
    pub table: Option<Table>,
    pub visual: Option<Box<Visual>>,
    pub footnote: Option<std::rc::Rc<str>>,
}

#[derive(Debug, Default)]
pub struct Table {
    pub header: Vec<Block>,
    pub rows: Vec<Vec<Block>>,
    pub alignments: Vec<Alignment>,
}

impl Table {
    pub fn lines(&self) -> impl Iterator<Item = &[Block]> {
        (!self.header.is_empty())
            .then_some(self.header.as_slice())
            .into_iter()
            .chain(self.rows.iter().map(Vec::as_slice))
    }

    pub fn alignment(&self, column: usize) -> Alignment {
        self.alignments
            .get(column)
            .copied()
            .unwrap_or(Alignment::None)
    }
}

impl Block {
    pub fn push(&mut self, value: &str, style: &Style) {
        let start = self.text.len();
        self.text.push_str(value);
        if !value.is_empty() && *style != Style::default() {
            self.spans.push((start..self.text.len(), style.clone()));
        }
    }

    fn flush(&mut self, blocks: &mut Vec<Block>) {
        if self.rule
            || self.list_marker.is_some()
            || !self.text.is_empty()
            || self.table.is_some()
            || self.visual.is_some()
        {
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
    parse_blocks(input, |_| None, false)
}

pub fn parse_answer(input: &str) -> Vec<Block> {
    parse_answer_links(input, |_| None)
}

pub fn parse_answer_links(input: &str, local: impl Fn(&str) -> Option<String>) -> Vec<Block> {
    parse_blocks(input, local, true)
}

// CommonMark treats \[ and \] as escaped punctuation. Translate matched
// pairs in prose to pulldown's same-length $$ delimiters. Keep the original
// offsets for copying, links, and diagrams. Code and HTML stay untouched.
fn display_delimiters(mut source: Cow<'_, str>) -> Cow<'_, str> {
    if !source.contains(r"\[") || !source.contains(r"\]") {
        return source;
    }
    let mut pairs = Vec::new();
    let mut open = None;
    let mut code = false;
    for (event, range) in
        parser(&source, Options::ENABLE_FOOTNOTES | Options::ENABLE_MATH).into_offset_iter()
    {
        match event {
            Start(Tag::CodeBlock(_)) => code = true,
            End(TagEnd::CodeBlock) => code = false,
            Text(ref text) if !code && text.starts_with(['[', ']']) && range.start > 0 => {
                let at = range.start - 1;
                let before = &source[..range.start];
                let slashes = before.len() - before.trim_end_matches('\\').len();
                if slashes.is_multiple_of(2) {
                    continue;
                }
                if text.starts_with('[') {
                    open = Some(at);
                } else if let Some(start) = open.take()
                    && start + 2 < at
                {
                    pairs.push((start, at));
                }
            }
            Text(_)
            | SoftBreak
            | HardBreak
            | Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough)
            | End(TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough) => {}
            _ => open = None,
        }
    }
    for (start, end) in pairs {
        source.to_mut().replace_range(start..start + 2, "$$");
        source.to_mut().replace_range(end..end + 2, "$$");
    }
    source
}

/// Keep Markdown as the text alternative, with a description in place of each image.
pub fn accessible_answer(input: &str) -> Cow<'_, str> {
    if !input.contains("<!-- zentrale-") {
        return Cow::Borrowed(input);
    }
    let mut previous = 0;
    let mut plain = String::new();
    let source = visual::protect_comments(input);
    for (event, range) in parser(&source, Options::ENABLE_FOOTNOTES).into_offset_iter() {
        if matches!(event, Start(Tag::HtmlBlock))
            && let Some(comment) = visual::comment(&input[range.clone()])
        {
            plain.push_str(&input[previous..range.start]);
            if let Some(visual) = Visual::parse(comment) {
                plain.push_str(&visual.label());
                plain.push('\n');
            }
            previous = range.end;
        }
    }
    if previous == 0 {
        return Cow::Borrowed(input);
    }
    plain.push_str(&input[previous..]);
    Cow::Owned(plain)
}

fn parse_blocks(input: &str, local: impl Fn(&str) -> Option<String>, visuals: bool) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut current = Block::default();
    let mut table_block = Block::default();
    let mut table = Table::default();
    let mut cells = Vec::new();
    let mut lists = Vec::new();
    let mut quotes = 0usize;
    let mut style = Style::default();
    let mut styles = Vec::new();
    let mut visual_html = false;
    let mut options = Options::ENABLE_FOOTNOTES;
    let source = if visuals {
        options |= Options::ENABLE_MATH;
        display_delimiters(visual::protect_comments(input))
    } else {
        Cow::Borrowed(input)
    };
    let mut after_display = false;
    for (event, range) in parser(&source, options).into_offset_iter() {
        current.list_depth = lists.len().min(7);
        current.quote = quotes > 0;
        if std::mem::take(&mut after_display) && matches!(event, SoftBreak | HardBreak) {
            continue;
        }
        match event {
            Start(Tag::HtmlBlock)
                if visuals && let Some(comment) = visual::comment(&input[range.clone()]) =>
            {
                if let Some(visual) = Visual::parse(comment) {
                    current.visual = Some(Box::new(visual));
                    current.flush(&mut blocks);
                }
                visual_html = true;
            }
            Html(_) if visual_html => {}
            End(TagEnd::HtmlBlock) if visual_html => visual_html = false,
            Start(Tag::Heading { level, .. }) => current.heading = level as u8,
            Start(Tag::BlockQuote(_)) => quotes += 1,
            End(TagEnd::BlockQuote(_)) => quotes = quotes.saturating_sub(1),
            Start(Tag::FootnoteDefinition(name)) => {
                current.flush(&mut blocks);
                current.footnote = Some(name.as_ref().into());
                current.text.push_str(&format!("[{name}] "));
            }
            FootnoteReference(name) => current.push(
                &format!("[{name}]"),
                &Style {
                    note: Some(name.as_ref().into()),
                    ..style.clone()
                },
            ),
            Start(Tag::List(start)) => {
                current.flush(&mut blocks);
                lists.push(start);
            }
            End(TagEnd::List(_)) => {
                lists.pop();
            }
            Start(Tag::Item) => {
                current.list_marker = Some(if let Some(Some(n)) = lists.last_mut() {
                    let marker = format!("{n}.");
                    *n = n.saturating_add(1);
                    marker
                } else {
                    "•".to_owned()
                });
            }
            Start(Tag::CodeBlock(kind)) => {
                if !current.text.is_empty() {
                    current.flush(&mut blocks);
                }
                current.code = Some(match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                });
            }
            Start(Tag::Table(alignments)) => {
                table_block.list_marker = current.list_marker.take();
                table_block.list_depth = current.list_depth;
                table_block.quote = current.quote;
                current.flush(&mut blocks);
                table.alignments = alignments;
            }
            End(TagEnd::TableCell) => cells.push(std::mem::take(&mut current)),
            End(TagEnd::TableHead) => table.header = std::mem::take(&mut cells),
            End(TagEnd::TableRow) => table.rows.push(std::mem::take(&mut cells)),
            End(TagEnd::Table) => {
                table_block.table = Some(std::mem::take(&mut table));
                table_block.flush(&mut blocks);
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
            InlineMath(ref tex) | DisplayMath(ref tex) => {
                let literal = &input[range];
                let tex = tex.trim();
                if tex.is_empty() || tex.len() > 4096 {
                    current.push(literal, &style);
                    continue;
                }
                let display = matches!(event, DisplayMath(_)) && table.alignments.is_empty();
                if display && !current.text.is_empty() {
                    if current.text.ends_with('\n')
                        && current
                            .spans
                            .last()
                            .is_none_or(|(r, _)| r.end < current.text.len())
                    {
                        current.text.pop();
                    }
                    current.flush(&mut blocks);
                    current.list_depth = lists.len().min(7);
                    current.quote = quotes > 0;
                }
                current.push(
                    literal,
                    &Style {
                        math: Some(Formula {
                            tex: tex.into(),
                            display,
                        }),
                        ..style.clone()
                    },
                );
                if display {
                    current.flush(&mut blocks);
                    after_display = true;
                }
            }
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
            TaskListMarker(done) => {
                let check = if done { '☑' } else { '☐' };
                if let Some(marker) = current
                    .list_marker
                    .as_mut()
                    .filter(|_| lists.last().is_some_and(Option::is_some))
                {
                    marker.push(' ');
                    marker.push(check);
                } else {
                    current.list_marker = Some(check.to_string());
                }
            }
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
    fn visuals_appear_between_paragraphs_as_soon_as_the_comment_closes() {
        let figure = "<!-- zentrale-visual v1\n<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 360 120\" fill=\"none\"><title>Auswahl</title><desc>Der Server ist erreichbar.</desc><path stroke=\"currentColor\" d=\"M0 50H100\"/><text fill=\"currentColor\">A &amp; B</text></svg>\n-->";
        let answer = format!("Davor.\n\n{figure}\n\nDanach.");
        let blocks = parse_answer(&answer);
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].text, "Davor.");
        assert_eq!(blocks[2].text, "Danach.");
        let visual = blocks[1].visual.as_ref().unwrap();
        let Drawing::Svg(svg) = &visual.drawing else {
            panic!("expected SVG")
        };
        assert_eq!(svg.aspect_ratio(), 3.);
        assert_eq!(visual.label(), "Auswahl. Der Server ist erreichbar.");
        assert!(svg.svg(0x9a8bcd).contains("A &amp; B"));
        assert!(svg.svg(0x9a8bcd).contains("color=\"#9a8bcd\""));
        assert!(!accessible_answer(&answer).contains("<svg"));
        assert!(accessible_answer(&answer).contains(&visual.label()));
        let open = format!("Davor.\n\n{}", figure.trim_end_matches("-->"));
        assert_eq!(parse_answer(&open).len(), 1);
        let code = format!("```markdown\n{figure}\n```");
        assert_eq!(parse_answer(&code)[0].code.as_deref(), Some("markdown"));
        assert_eq!(accessible_answer(&code), code);
        assert!(parse(figure)[0].visual.is_none());
    }

    #[test]
    fn visual_comments_reject_active_content_and_preserve_the_reply() {
        for unsafe_svg in [
            "<svg viewBox=\"0 0 8 8\" onload=\"alert(1)\"><rect width=\"8\" height=\"8\"/></svg>",
            "<svg viewBox=\"0 0 8 8\"><image href=\"https://example.test/hidden\"/></svg>",
            "<svg viewBox=\"0 0 8 8\"><path fill=\"url(https://example.test/color)\" d=\"M0 0L8 8\"/></svg>",
            "<svg viewBox=\"0 0 80000 80000\"><rect width=\"8\" height=\"8\"/></svg>",
            "<svg viewBox=\"0 0 8 8\"><foreignObject><p>Markup</p></foreignObject></svg>",
            "<svg viewBox=\"0 0 8 8\"><script>alert(1)</script></svg>",
            "<svg viewBox=\"0 0 8 8\"><path marker-end=\"url(https://example.test/arrow)\" d=\"M0 0L8 8\"/></svg>",
            "<svg viewBox=\"0 0 8 8\"><defs><marker id=\"a\"><path marker-end=\"url(#a)\" d=\"M0 0L8 8\"/></marker></defs></svg>",
        ] {
            let body = format!("Text.\n\n<!-- zentrale-visual v1\n{unsafe_svg}\n-->\n\nWeiter.");
            let blocks = parse_answer(&body);
            assert_eq!(blocks.len(), 2, "{unsafe_svg}");
            assert_eq!(blocks[1].text, "Weiter.");
            assert!(!accessible_answer(&body).contains(unsafe_svg));
        }
    }

    #[test]
    fn diagram_skips_nested_comments_and_accepts_local_arrows() {
        let open = r##"Davor.

<!-- zentrale-visual v1
<svg viewBox="0 0 40 20"><title>Verbindung</title>
<defs><marker id="arrow" markerWidth="4" markerHeight="4" refX="3" refY="2" orient="auto">
  <path d="M0 0L4 2L0 4Z"/>
</marker></defs>
<!-- Verbindung mit Pfeil -->

<line x1="2" y1="10" x2="38" y2="10" marker-end="url(#arrow)"/>"##;
        assert_eq!(parse_answer(open).len(), 1);
        assert_eq!(accessible_answer(open).trim_end(), "Davor.");
        let source = format!("{open}\n</svg>\n-->\n\n## Danach");
        let blocks = parse_answer(&source);
        assert_eq!(blocks.len(), 3);
        let visual = blocks[1].visual.as_ref().unwrap();
        let Drawing::Svg(svg) = &visual.drawing else {
            panic!("expected SVG")
        };
        assert!(svg.svg(0).contains("marker-end=\"url(#arrow)\""));
        assert!(!svg.svg(0).contains("<!--"));
        assert_eq!(blocks[2].heading, 2);
        assert_eq!(
            accessible_answer(&source),
            "Davor.\n\nVerbindung\n\n## Danach"
        );

        let fenced = format!("```markdown\n{source}\n```");
        assert!(
            parse_answer(&fenced)[0]
                .text
                .contains("<!-- Verbindung mit Pfeil -->")
        );
        assert_eq!(accessible_answer(&fenced), fenced);
    }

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
        assert_eq!(doc[4].list_marker.as_deref(), Some("4."));
        assert_eq!(doc[4].text, "vier");
        assert_eq!(doc[5].code.as_deref(), Some("rust"));
        assert_eq!(doc[5].text, "let a = 1;");
    }

    #[test]
    fn list_markers_and_continuations_are_separate_from_styled_text() {
        let doc = parse(
            "7. **Einstieg** und Text\n\n   Zweiter Absatz\n\n   - Tiefer\n   - [x] Fertig\n\n8. Abschluss\n\nAußerhalb",
        );
        let rows: Vec<_> = doc
            .iter()
            .map(|b| (b.list_depth, b.list_marker.as_deref(), b.text.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                (1, Some("7."), "Einstieg und Text"),
                (1, None, "Zweiter Absatz"),
                (2, Some("•"), "Tiefer"),
                (2, Some("☑"), "Fertig"),
                (1, Some("8."), "Abschluss"),
                (0, None, "Außerhalb"),
            ]
        );
        assert_eq!(doc[0].spans[0].0, 0..8);
    }

    #[test]
    fn tables_and_untrusted_content_stay_text() {
        let doc = parse(
            "| A | B |\n|:---:|---:|\n| 3 | **4** |\n\n| C |\n|---|\n| 5 |\n\n[x](javascript:alert(1)) ![image](data:text/html,test) <b>safe</b>",
        );
        let table = doc[0].table.as_ref().unwrap();
        assert_eq!(table.header[1].text, "B");
        assert_eq!(table.alignments, [Alignment::Center, Alignment::Right]);
        assert_eq!(table.rows[0][0].text, "3");
        assert!(table.rows[0][1].spans[0].1.strong);
        assert_eq!(doc[1].table.as_ref().unwrap().rows[0][0].text, "5");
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

    #[test]
    fn footnotes_keep_their_reference_and_destination() {
        let doc = parse("Ein Satz.[^quelle]\n\n[^quelle]: **Nachweis**");
        let reference = &doc[0].spans[0];
        assert_eq!(&doc[0].text[reference.0.clone()], "[quelle]");
        assert_eq!(reference.1.note, doc[1].footnote);
        assert_eq!(doc[1].text, "[quelle] Nachweis");
    }
}
