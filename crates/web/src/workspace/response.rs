use super::*;
use crate::markdown::{Alignment, Block, Drawing, Svg, Table, Visual};
use gpui_kit::{
    Bounds, Corners, CursorStyle, DevicePixels, Element, ElementId, FontStyle, FontWeight,
    GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, InspectorElementId, InteractiveText,
    LayoutId, Pixels, StrikethroughStyle, StyledText, Subscription, SvgSize, TextLayout,
    UnderlineStyle,
    base::{
        TextSelection, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun,
        TouchHandleLayout,
    },
    canvas,
    component::{
        message::{Message as KitMessage, MessageContent, MessageHeader},
        scroll::ScrollableElement,
        separator::Separator,
        shimmer::ShimmerText,
    },
    fill, point, size,
};
use std::cell::Cell;
use std::hash::{DefaultHasher, Hash, Hasher};
use web_sys::{ClipboardEvent, HtmlAnchorElement, Url};

mod math;
type SelectionHitbox = Rc<Cell<Option<Hitbox>>>;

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
                    .closest("#draft, #side-draft, #panel, input, dialog, [contenteditable]")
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

pub(super) fn web_url(url: &str) -> Option<Url> {
    let url = Url::new(url).ok()?;
    (matches!(url.protocol().as_str(), "http:" | "https:")
        && url.username().is_empty()
        && url.password().is_empty())
    .then_some(url)
}

pub(super) fn open(url: &str) {
    if super::export::download_attachment(url) {
        return;
    }
    let Some(url) = web_url(url) else { return };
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

enum Target {
    Url(Rc<str>),
    Note(ScrollHandle, usize),
}

type Notes<'a> = (&'a HashMap<Rc<str>, usize>, &'a ScrollHandle);

// Each level reserves a 16px marker and an 8px gap.
const LIST_GUTTER: f32 = 24.;

fn list_indent(depth: usize) -> f32 {
    if depth == 0 {
        0.
    } else {
        6. + depth as f32 * LIST_GUTTER
    }
}

fn list_marker(text: String, height: Pixels) -> gpui_kit::Div {
    div()
        .min_w(px(16.))
        .flex_shrink_0()
        .text_right()
        .text_sm()
        .line_height(height)
        .text_color(color(MUTED))
        .child(text)
}

fn has_math(block: &Block) -> bool {
    block.spans.iter().any(|(_, style)| style.math.is_some())
}

fn inline(
    block: &Block,
    confirmed: bool,
    notes: Option<Notes<'_>>,
    hitbox: Option<SelectionHitbox>,
) -> gpui_kit::AnyElement {
    if has_math(block) {
        return math::Paragraph {
            text: block.text.clone(),
            spans: block.spans.clone(),
            marker: block.list_marker.clone(),
            indent: list_indent(block.list_depth),
            confirmed,
            hitbox,
        }
        .into_any_element();
    }
    let mut run = inline_run(block, confirmed, notes);
    run.selection_hitbox = hitbox;
    run.into_any_element()
}

fn inline_run(block: &Block, confirmed: bool, notes: Option<Notes<'_>>) -> SelectableRun {
    let mut links = Vec::new();
    let mut ranges = Vec::new();
    let mut fonts = Vec::new();
    let spans = block.spans.iter().map(|(range, style)| {
        let note = notes.and_then(|(indices, scroll)| {
            indices
                .get(style.note.as_ref()?)
                .map(|i| Target::Note(scroll.clone(), *i))
        });
        let visible_link = note.is_some() || style.link.is_some() && (confirmed || notes.is_none());
        let target = note.or_else(|| {
            style
                .link
                .as_ref()
                .filter(|_| confirmed)
                .cloned()
                .map(Target::Url)
        });
        if let Some(target) = target {
            links.push(target);
            ranges.push(range.clone());
        }
        if style.code {
            fonts.push((range.clone(), SharedString::from("JetBrains Mono")));
        }
        (
            range.clone(),
            HighlightStyle {
                fade_out: style.math.as_ref().map(|_| 1.),
                color: visible_link.then(|| color(ACCENT).into()),
                underline: (visible_link || style.underline).then(|| UnderlineStyle {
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
            },
        )
    });
    let text: SharedString = block.text.clone().into();
    let styled = StyledText::new(text.clone())
        .with_highlights(spans)
        .with_font_family_overrides(fonts);
    let id = if has_math(block) { "math-text" } else { "text" };
    let mut run = SelectableRun::new(id, text, styled);
    run.element = run.element.on_click(ranges, move |i, window, cx| {
        if !TextSelection::has_selection(window, cx) {
            match &links[i] {
                Target::Url(url) => open(url),
                Target::Note(scroll, row) => {
                    scroll.scroll_to_item(*row);
                    window.refresh();
                }
            }
        }
    });
    run
}

// InteractiveText supplies the styled layout and link hit testing. Register that same
// layout with the kit so drags can span links, paragraphs, code and chat bubbles.
pub(crate) struct SelectableRun {
    text: SharedString,
    layout: TextLayout,
    element: InteractiveText,
    selection_hitbox: Option<SelectionHitbox>,
    formulas: Vec<math::Equation>,
}

impl SelectableRun {
    fn new(id: &'static str, text: SharedString, styled: StyledText) -> Self {
        Self {
            text,
            layout: styled.layout().clone(),
            element: InteractiveText::new(id, styled),
            selection_hitbox: None,
            formulas: Vec::new(),
        }
    }

    pub(crate) fn plain(id: &'static str, text: &str) -> Self {
        let text: SharedString = text.to_owned().into();
        Self::new(id, text.clone(), StyledText::new(text))
    }

    pub(crate) fn code(id: &'static str, text: &str, language: &str) -> Self {
        use zentrale_transcript::syntax::{Token, spans};
        let styles = spans(text, language).into_iter().map(|(range, token)| {
            let tone = match token {
                Token::Keyword => (0x7738a5, 0xd4a5fa),
                Token::Command => (0x095ba1, 0x8ac7ff),
                Token::String => (0x146345, 0x8fd4aa),
                Token::Number => (0x925008, 0xf3bd7a),
                Token::Comment => MUTED,
                Token::Operator => (0x684889, 0xc3abd8),
            };
            (
                range,
                HighlightStyle {
                    color: Some(color(tone).into()),
                    ..Default::default()
                },
            )
        });
        let text: SharedString = text.to_owned().into();
        Self::new(
            id,
            text.clone(),
            StyledText::new(text).with_highlights(styles),
        )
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
        for formula in &self.formulas {
            formula.paint(&self.layout, window);
        }
        let selection_hitbox = self
            .selection_hitbox
            .as_ref()
            .and_then(|hitbox| hitbox.take())
            .unwrap_or_else(|| hitbox.clone());
        let mut registration = TextSelectionRegistration::new(selection_hitbox, bounds)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(handle, window, cx)
            .in_paint_order();
        let run = TextSelectionRun::new(self.text.clone(), self.layout.clone(), bounds);
        let projection = handle.update_runs(&[run], cx);
        if !self.formulas.is_empty() {
            let selected = projection.ranges()[0]
                .as_ref()
                .map(|range| math::selected(&self.text, range.clone(), &self.formulas))
                .unwrap_or_default();
            handle.copy_with(move |_| selected.clone(), cx);
        }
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

pub(crate) fn prose<'a>(
    blocks: impl IntoIterator<Item = &'a Block>,
    confirmed: bool,
) -> gpui_kit::Div {
    render_prose(blocks, confirmed, None)
}

pub(super) fn file_prose(
    blocks: &[Block],
    confirmed: bool,
    scroll: &ScrollHandle,
) -> gpui_kit::Div {
    let indices = blocks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| b.footnote.clone().map(|id| (id, i)))
        .collect();
    render_prose(blocks, confirmed, Some((&indices, scroll)))
}

fn render_table(table: &Table, confirmed: bool, notes: Option<Notes<'_>>) -> gpui_kit::Div {
    let columns = table.lines().map(<[Block]>::len).max().unwrap_or_default();
    let mut content = div()
        .grid()
        .grid_cols(u16::try_from(columns).unwrap_or(u16::MAX))
        .w(px(100. * columns as f32))
        .min_w_full()
        .text_sm()
        .line_height(px(20.));
    for (index, cells) in table.lines().enumerate() {
        let header = index == 0 && !table.header.is_empty();
        let surface = || {
            div()
                .when(index > 0, |cell| {
                    cell.border_t_1().border_color(color(LINE))
                })
                .when(header, |cell| {
                    cell.bg(color(CODE)).font_weight(FontWeight::SEMIBOLD)
                })
        };
        for (column, cell) in cells.iter().enumerate() {
            let container = surface()
                .id(index * columns + column)
                .relative()
                .flex()
                .items_start()
                .px(px(12.))
                .py(px(7.));
            let container = match table.alignment(column) {
                Alignment::Right => container.justify_end(),
                Alignment::Center => container.justify_center(),
                Alignment::Left | Alignment::None => container.justify_start(),
            };
            // TextLayout measures from the element origin. Position the run
            // itself so hit testing, selection and paint use the same origin.
            let selection_hitbox = Rc::new(Cell::new(None));
            let run = inline(cell, confirmed, notes, Some(selection_hitbox.clone()));
            // A drag can start or end in the whitespace of this cell.
            let cell_hitbox = canvas(
                move |bounds, window, _| {
                    selection_hitbox
                        .set(Some(window.insert_hitbox(bounds, HitboxBehavior::Normal)));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0();
            content = content.child(
                container
                    .child(cell_hitbox)
                    .child(div().min_w_0().child(run)),
            );
        }
        if cells.len() < columns {
            let span = u16::try_from(columns - cells.len()).unwrap_or(u16::MAX);
            content = content.child(surface().col_span(span));
        }
    }
    div()
        .flex()
        .w_full()
        .min_w_0()
        .rounded(px(8.))
        .overflow_hidden()
        .border_1()
        .border_color(color(LINE))
        .child(
            div()
                .w_full()
                .h_auto()
                .child(content)
                .overflow_x_scrollbar()
                .id("table-scroll"),
        )
}

fn render_svg(visual: &Svg) -> impl IntoElement + use<> {
    const MAX_RASTER_EDGE: f32 = 3072.;
    const MAX_RASTER_PIXELS: f32 = 3_000_000.;

    let ratio = visual.aspect_ratio();
    let mut hash = DefaultHasher::new();
    let svg = visual.svg(crate::appearance::current().color(INK));
    svg.hash(&mut hash);
    canvas(
        move |bounds, window, cx| {
            if !window.content_mask().bounds.intersects(&bounds) {
                return None;
            }
            // Match the device-pixel rectangle used by paint_image so the
            // image sampler doesn't blur a raster that already fits.
            let snapped = Bounds::from_corners(
                window.pixel_snap_point(bounds.origin),
                window.pixel_snap_point(bounds.bottom_right()),
            )
            .scale(window.scale_factor());
            let width = snapped.size.width.0.round();
            let height = snapped.size.height.0.round();
            if width <= 0. || height <= 0. {
                return None;
            }
            let scale = (MAX_RASTER_EDGE / width.max(height))
                .min((MAX_RASTER_PIXELS / (width * height)).sqrt())
                .min(1.);
            let width = (width * scale).floor().max(1.) as i32;
            let height = (height * scale).floor().max(1.) as i32;
            let mut hash = hash.clone();
            (width, height).hash(&mut hash);
            window
                .use_keyed_state(("diagram-image", hash.finish()), cx, |_, cx| {
                    let renderer = cx.svg_renderer();
                    let svg = renderer.parse_svg(svg.as_bytes()).ok()?;
                    renderer
                        .render_parsed(
                            &svg,
                            SvgSize::ExactSize(size(DevicePixels(width), DevicePixels(height))),
                        )
                        .ok()
                })
                .read(cx)
                .clone()
        },
        |bounds, image, window, _| {
            if let Some(image) = image {
                let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
            }
        },
    )
    .w_full()
    .max_w(px(544. * ratio))
    .aspect_ratio(ratio)
}

fn render_visual(visual: &Visual) -> gpui_kit::Div {
    let graphic = match &visual.drawing {
        Drawing::Svg(svg) => render_svg(svg).into_any_element(),
        Drawing::Tikz(source) => super::tikz::Picture {
            source: source.clone(),
            description: visual.description.clone(),
        }
        .into_any_element(),
    };
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .child(graphic)
        .when(!visual.title.is_empty(), |figure| {
            figure.child(
                div()
                    .text_sm()
                    .text_color(color(MUTED))
                    .child(SelectableRun::plain("diagram-title", &visual.title)),
            )
        })
}

fn render_prose<'a>(
    blocks: impl IntoIterator<Item = &'a Block>,
    confirmed: bool,
    notes: Option<Notes<'_>>,
) -> gpui_kit::Div {
    let mut body = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .pb_1()
        .px_1();
    let mut previous_list = false;
    for (i, b) in blocks.into_iter().enumerate() {
        let in_list = b.list_depth > 0;
        let mut layout = div()
            .id(i)
            .flex()
            .flex_shrink_0()
            .min_w_0()
            .line_height(px(24.));
        if i > 0 {
            layout = layout.mt(px(if previous_list && in_list { 4. } else { 12. }));
        }
        previous_list = in_list;
        if in_list {
            layout = layout.ml(px(list_indent(b.list_depth) - LIST_GUTTER));
            // A math paragraph lays out its own marker once the formula
            // metrics are available. Continuations still reserve the gutter.
            if b.list_marker.is_none() || !has_math(b) {
                layout = layout.gap_2().child(list_marker(
                    b.list_marker.clone().unwrap_or_default(),
                    px(24.),
                ));
            }
        }
        let mut row = div().id("block").flex_1().min_w_0();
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
                        .child(SelectableRun::code("code-text", code, lang)),
                );
        } else if let Some(table) = &b.table {
            row = row.child(render_table(table, confirmed, notes));
        } else if let Some(visual) = &b.visual {
            row = row.child(render_visual(visual));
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
                    .font_weight(FontWeight::BOLD)
                    .pt_1()
                    .text_size(px(if b.heading == 1 { 21. } else { 18. }));
            }
            row = row.child(inline(b, confirmed, notes, None));
        }
        body = body.child(layout.child(row));
    }
    body
}

pub(super) fn retry(label: String) -> impl IntoElement {
    div()
        .id("response-retry")
        .flex_shrink_0()
        .min_w_0()
        .py_2()
        .text_sm()
        .text_color(color(MUTED))
        .child(label)
}

pub(super) fn pending(label: &'static str) -> impl IntoElement {
    div()
        .id("response-pending")
        .flex_shrink_0()
        .pt_2()
        .pb_1()
        .text_sm()
        .text_color(color(MUTED))
        .child(ShimmerText::new(label).highlight_color(color(INK)))
}

pub(super) fn thinking(text: &str) -> impl IntoElement {
    let mut tail: Vec<_> = text.split_whitespace().rev().take(32).collect();
    tail.reverse();
    div()
        .id("response-thinking")
        .flex_shrink_0()
        .min_w_0()
        .child(pending(tr("Denkt nach …")))
        .child(
            div()
                .max_h(px(60.))
                .overflow_hidden()
                .text_sm()
                .line_height(px(20.))
                .text_color(color(MUTED))
                .child(tail.join(" ")),
        )
}

pub(super) fn answer(
    model_name: &str,
    provider_brand: &str,
    blocks: &[Block],
    source: Option<&str>,
    duration_millis: Option<u64>,
) -> impl IntoElement {
    let model_name = zentrale_transcript::model_title(model_name);
    KitMessage::new()
        .id("answer")
        .gap_1()
        .when(!model_name.is_empty(), |message| {
            message.header(
                MessageHeader::new().w_full().content_inset(false).child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(MUTED))
                        .children(provider_icons::icon(provider_brand))
                        .child(div().min_w_0().truncate().child(model_name.to_owned())),
                ),
            )
        })
        .content(MessageContent::new().child(prose(blocks, source.is_some()).px_0()))
        .when_some(source, |message, text| {
            message.footer(
                message_actions(text).when_some(duration_millis, |footer, duration| {
                    footer.child(crate::conversation::format_duration(duration))
                }),
            )
        })
}
