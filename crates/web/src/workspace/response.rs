use super::*;
use crate::markdown::Block;
use gpui_kit::{
    FontStyle, FontWeight, HighlightStyle, InteractiveText, StrikethroughStyle, StyledText,
    UnderlineStyle,
    component::{
        message::{Message as KitMessage, MessageContent, MessageHeader},
        separator::Separator,
    },
};
use web_sys::{HtmlAnchorElement, Url};

fn open(url: &str) {
    let Ok(url) = Url::new(url) else { return };
    if !matches!(url.protocol().as_str(), "http:" | "https:")
        || !url.username().is_empty()
        || !url.password().is_empty()
    {
        return;
    }
    let link: HtmlAnchorElement = crate::browser::window()
        .document()
        .unwrap()
        .create_element("a")
        .unwrap()
        .unchecked_into();
    link.set_target("_blank");
    link.set_rel("noopener noreferrer");
    link.set_href(&url.href());
    link.click();
}

fn inline(block: &Block, confirmed: bool) -> InteractiveText {
    let mut links = Vec::new();
    let mut ranges = Vec::new();
    let mut fonts = Vec::new();
    let spans = block.spans.iter().map(|(range, style)| {
        if confirmed && let Some(link) = &style.link {
            links.push(link.clone());
            ranges.push(range.clone());
        }
        if style.code {
            fonts.push((range.clone(), SharedString::from("JetBrains Mono")));
        }
        (
            range.clone(),
            HighlightStyle {
                color: style.link.as_ref().map(|_| color(ACCENT).into()),
                underline: style.link.as_ref().map(|_| UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                background_color: style.code.then(|| color(CODE).into()),
                font_weight: style.strong.then_some(FontWeight::BOLD),
                font_style: style.emphasis.then_some(FontStyle::Italic),
                strikethrough: style.strike.then(|| StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                }),
                ..Default::default()
            },
        )
    });
    let text = StyledText::new(block.text.clone())
        .with_highlights(spans)
        .with_font_family_overrides(fonts);
    InteractiveText::new("text", text).on_click(ranges, move |i, _, _| open(&links[i]))
}

fn select(label: &'static str, text: &str) -> impl IntoElement {
    let text = text.to_owned();
    gpui_kit::component::button::Button::new(label)
        .ghost()
        .xsmall()
        .text_color(color(MUTED))
        .label(label)
        .on_click(move |_, _, _| {
            Form::new(label, tr("Schließen"), "", json!({}))
                .readonly(tr("Zum Kopieren auswählen"), &text)
                .save();
            if let Some(field) = crate::browser::window()
                .document()
                .unwrap()
                .query_selector("#controls textarea")
                .ok()
                .flatten()
            {
                field
                    .unchecked_into::<web_sys::HtmlTextAreaElement>()
                    .select()
            }
        })
}

pub(super) fn answer(blocks: &[Block], source: Option<&str>) -> impl IntoElement {
    let confirmed = source.is_some();
    let mut header = div()
        .w_full()
        .flex()
        .justify_between()
        .items_center()
        .text_xs()
        .text_color(color(INK))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .child(mark(22.))
                .child("Zentrale"),
        );
    if let Some(text) = source {
        header = header.child(select(tr("Text auswählen"), text));
    }
    let mut body = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .pb_3()
        .px_1()
        .gap_3();
    for (i, b) in blocks.iter().enumerate() {
        let mut row = div()
            .id(i)
            .flex_shrink_0()
            .min_w_0()
            .line_height(px(24.))
            .ml(px(b.indent as f32 * 16.));
        if b.rule {
            row = row.child(Separator::horizontal());
        } else if let Some(lang) = &b.code {
            let code = b.text.strip_suffix('\n').unwrap_or(&b.text);
            let mut title = div()
                .flex()
                .justify_between()
                .text_color(color(MUTED))
                .text_xs()
                .child(if lang.is_empty() {
                    tr("Code").to_owned()
                } else {
                    lang.clone()
                });
            if confirmed {
                title = title.child(select(tr("Code auswählen"), code));
            }
            row = row
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .bg(color(CODE))
                .rounded_md()
                .child(title)
                .child(
                    div()
                        .id("code")
                        .overflow_x_scroll()
                        .whitespace_nowrap()
                        .font_family("JetBrains Mono")
                        .text_sm()
                        .child(code.to_owned()),
                );
        } else if !b.cells.is_empty() {
            row = row
                .flex()
                .w_full()
                .overflow_x_scroll()
                .border_b_1()
                .border_color(color(LINE));
            for (index, cell) in b.cells.iter().enumerate() {
                row = row.child(
                    div()
                        .id(index)
                        .flex_1()
                        .min_w(px(95.))
                        .px_2()
                        .py_1()
                        .child(inline(cell, confirmed)),
                );
            }
        } else {
            if b.quote {
                row = row
                    .border_l_2()
                    .border_color(color(ACCENT))
                    .pl_3()
                    .text_color(color(MUTED));
            }
            if b.heading > 0 {
                row = row
                    .font_weight(FontWeight::SEMIBOLD)
                    .pt_1()
                    .text_size(px(if b.heading == 1 { 21. } else { 18. }));
            }
            row = row.child(inline(b, confirmed));
        }
        body = body.child(row);
    }
    KitMessage::new()
        .header(
            MessageHeader::new()
                .w_full()
                .content_inset(false)
                .child(header),
        )
        .content(MessageContent::new().child(body))
}
