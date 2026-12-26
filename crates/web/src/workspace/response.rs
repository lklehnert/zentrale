use super::*;
use crate::markdown::Block;
use gpui_kit::{
    Bounds, CursorStyle, Element, ElementId, FontStyle, FontWeight, GlobalElementId,
    HighlightStyle, Hitbox, InspectorElementId, InteractiveText, LayoutId, Pixels,
    StrikethroughStyle, StyledText, Subscription, TextLayout, UnderlineStyle,
    base::{
        TextSelection, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun,
        TouchHandleLayout,
    },
    component::{
        message::{Message as KitMessage, MessageContent, MessageHeader},
        separator::Separator,
    },
    fill, point, size,
};
use web_sys::{ClipboardEvent, HtmlAnchorElement, Url};

pub(super) fn install_copy(window: &Window, cx: &App) {
    let handle = window.window_handle();
    let app = cx.to_async();
    let document = crate::browser::window().document().unwrap();
    let page = document.clone();
    let copy = Closure::<dyn Fn(ClipboardEvent)>::new(move |event: ClipboardEvent| {
        // GPUI focuses its IME mirror when the canvas is active. The browser
        // still owns copying from the composer's fields and any native dialog.
        let native_field = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .and_then(|target| {
                target
                    .closest("#draft, #side-draft, input, dialog, [contenteditable]")
                    .ok()
                    .flatten()
            })
            .is_some();
        let native_selection = page
            .get_selection()
            .ok()
            .flatten()
            .is_some_and(|s| !s.is_collapsed());
        if native_field || native_selection {
            return;
        }
        let Some(clipboard) = event.clipboard_data() else {
            return;
        };
        let _ = handle.update(&mut app.clone(), |_, window, cx| {
            let text = TextSelection::selected_text(window, cx);
            if !text.is_empty() && clipboard.set_data("text/plain", &text).is_ok() {
                event.prevent_default();
            }
        });
    });
    let _ = document.add_event_listener_with_callback("copy", copy.into_js_value().unchecked_ref());
}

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

fn inline(block: &Block, confirmed: bool) -> SelectableRun {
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
    let text: SharedString = block.text.clone().into();
    let styled = StyledText::new(text.clone())
        .with_highlights(spans)
        .with_font_family_overrides(fonts);
    let mut run = SelectableRun::new("text", text, styled);
    run.element = run.element.on_click(ranges, move |i, window, cx| {
        if !TextSelection::has_selection(window, cx) {
            open(&links[i]);
        }
    });
    run
}

// InteractiveText supplies the styled layout and link hit testing. Register that same
// layout with the kit so drags can span links, paragraphs, code and chat bubbles.
pub(super) struct SelectableRun {
    text: SharedString,
    layout: TextLayout,
    element: InteractiveText,
}

impl SelectableRun {
    fn new(id: &'static str, text: SharedString, styled: StyledText) -> Self {
        Self {
            text,
            layout: styled.layout().clone(),
            element: InteractiveText::new(id, styled),
        }
    }

    pub(super) fn plain(id: &'static str, text: &str) -> Self {
        let text: SharedString = text.to_owned().into();
        Self::new(id, text.clone(), StyledText::new(text))
    }
}

impl Element for SelectableRun {
    type RequestLayoutState = TextSelectionHandle;
    type PrepaintState = (Hitbox, TouchHandleLayout);

    fn id(&self) -> Option<ElementId> {
        self.element.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, TextSelectionHandle) {
        let handle = window.with_element_state(
            id.unwrap(),
            |state: Option<(TextSelectionHandle, Subscription)>, window| {
                let state = state.unwrap_or_else(|| {
                    let handle = TextSelectionHandle::new(self.text.clone(), cx);
                    let refresh = handle.refresh_window_on_change(window, cx);
                    (handle, refresh)
                });
                (state.0.clone(), state)
            },
        );
        (
            self.element.request_layout(id, inspector, window, cx).0,
            handle,
        )
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        handle: &mut TextSelectionHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let hitbox = self
            .element
            .prepaint(id, inspector, bounds, &mut (), window, cx);
        (hitbox, handle.prepaint_touch_handles(window, cx))
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        handle: &mut TextSelectionHandle,
        (hitbox, handles): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_cursor_style(CursorStyle::IBeam, hitbox);
        self.element
            .paint(id, inspector, bounds, &mut (), hitbox, window, cx);
        let mut registration = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(handle, window, cx)
            .in_paint_order();
        let run = TextSelectionRun::new(self.text.clone(), self.layout.clone(), bounds);
        let projection = handle.update_runs(&[run], cx);
        if let Some(range) = projection.ranges().first().and_then(Option::as_ref)
            && let (Some(start), Some(end)) = (
                self.layout.position_for_index(range.start),
                self.layout.position_for_index(range.end),
            )
        {
            let height = self.layout.line_height();
            let selected = gpui_kit::base::Theme::global(cx).tokens.colors.selection;
            let caret = size(px(1.), height);
            registration = registration
                .with_selection_edges(Bounds::new(start, caret), Bounds::new(end, caret));
            if start.y == end.y {
                window.paint_quad(fill(
                    Bounds::from_corners(
                        point(start.x.min(end.x), start.y),
                        point(start.x.max(end.x), end.y + height),
                    ),
                    selected,
                ));
            } else {
                for (from, to) in [
                    (start, point(bounds.right(), start.y + height)),
                    (
                        point(bounds.left(), start.y + height),
                        point(bounds.right(), end.y),
                    ),
                    (point(bounds.left(), end.y), point(end.x, end.y + height)),
                ] {
                    window.paint_quad(fill(Bounds::from_corners(from, to), selected));
                }
            }
        }
        handle.register(registration, window, cx);
        handle.paint_touch_handles(handles, color(ACCENT).into(), window, cx);
    }
}

pub(super) fn answer(blocks: &[Block], source: Option<&str>) -> impl IntoElement {
    let confirmed = source.is_some();
    let header = div()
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
    let mut body = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .pb_1()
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
            let title = div()
                .flex()
                .justify_between()
                .text_color(color(MUTED))
                .text_xs()
                .child(if lang.is_empty() {
                    tr("Code").to_owned()
                } else {
                    lang.clone()
                });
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
                        .child(SelectableRun::plain("code-text", code)),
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
        .id("answer")
        .gap_1()
        .header(
            MessageHeader::new()
                .w_full()
                .content_inset(false)
                .child(header),
        )
        .content(MessageContent::new().child(body))
        .when_some(source, |message, text| {
            message.footer(message_actions(text))
        })
}
