//! GPUI's StyledText lays out text runs only. Reserve one unbreakable word per
//! formula, then paint its glyphs at that word's actual wrapped position.
use super::*;
use crate::markdown::Style;
use crate::workspace::tikz::{self, Mode, Raster, State};
use gpui_kit::{IntoElement, RenderOnce};
use std::ops::Range;

#[derive(IntoElement)]
pub(super) struct Paragraph {
    pub text: String,
    pub spans: Vec<(Range<usize>, Style)>,
    pub marker: Option<String>,
    pub indent: f32,
    pub confirmed: bool,
    pub hitbox: Option<SelectionHitbox>,
}

pub(super) struct Equation {
    range: Range<usize>,
    source: String,
    raster: Raster,
    offset: f32,
}

impl RenderOnce for Paragraph {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let word = window
            .text_system()
            .shape_line("i".into(), size, &[style.to_run(1)], None);
        let advance = word.width.as_f32().max(1.);
        // Match GPUI's shaped line metrics. The web font descriptor uses
        // the opposite sign for descent from the laid-out glyphs.
        let baseline = (word.ascent - word.descent).as_f32() / 2.;
        let mut height = style.line_height_in_pixels(window.rem_size()).as_f32();
        let available = (window.viewport_size().width.as_f32() - 48. - self.indent).max(40.);
        let mut block = Block::default();
        let mut equations = Vec::new();
        let mut display = false;
        let mut previous = 0;
        for (range, mut span) in self.spans {
            block.text.push_str(&self.text[previous..range.start]);
            previous = range.end;
            let source = &self.text[range];
            if let Some(math) = &span.math {
                let mode = if math.display {
                    Mode::Display
                } else {
                    Mode::Inline
                };
                let state = tikz::load(math.tex.clone(), mode, window, cx);
                if let State::Ready(image) = state.read(cx) {
                    display = math.display;
                    let mut raster = image.clone();
                    if !display {
                        let scale = (size.as_f32() / 16.).min(available / raster.width);
                        raster.width *= scale;
                        raster.height *= scale;
                    }
                    // Inline equations share the prose baseline. Display math
                    // is centered both vertically and horizontally.
                    let offset = if display {
                        -raster.height / 2.
                    } else {
                        baseline - raster.baseline * raster.height
                    };
                    height = height.max(2. * (-offset).max(offset + raster.height) + 4.);
                    let count = (raster.width / advance).ceil().max(2.) as usize;
                    let start = block.text.len();
                    block.text.extend(std::iter::repeat_n('i', count));
                    // Use the base font for a predictable advance, even in bold or italic prose.
                    span.strong = false;
                    span.emphasis = false;
                    let range = start..block.text.len();
                    block.spans.push((range.clone(), span));
                    equations.push(Equation {
                        range,
                        source: source.into(),
                        raster,
                        offset,
                    });
                    continue;
                }
                // During loading or for unsupported commands keep readable,
                // selectable TeX instead of an empty line or a broken image.
                span.math = None;
            }
            block.push(source, &span);
        }
        block.text.push_str(&self.text[previous..]);
        let mut run = inline_run(&block, self.confirmed, None);
        run.formulas = equations;
        run.selection_hitbox = self.hitbox;
        let height = px(height.ceil());
        let line = div().line_height(height).child(run);
        let content = if display {
            div()
                .id("equation")
                .w_full()
                .overflow_x_scrollbar()
                .child(
                    div()
                        .w_auto()
                        .min_w_full()
                        .flex()
                        .justify_center()
                        .child(line.flex_shrink_0().whitespace_nowrap()),
                )
                .into_any_element()
        } else {
            line.into_any_element()
        };
        if let Some(marker) = self.marker {
            // Keep the marker level with the first line even if the
            // paragraph wraps or a tall inline integral increases its height.
            div()
                .flex()
                .gap_2()
                .child(list_marker(marker, height))
                .child(div().min_w_0().flex_1().child(content))
                .into_any_element()
        } else {
            content
        }
    }
}

impl Equation {
    pub(super) fn paint(&self, layout: &TextLayout, window: &mut Window) {
        // At a wrap boundary GPUI returns the end of the previous row.
        // Measure from inside the word, where the row is unambiguous.
        let Some(first) = layout.position_for_index(self.range.start + 1) else {
            return;
        };
        let Some(last) = layout.position_for_index(self.range.end) else {
            return;
        };
        let advance = if first.y == last.y {
            (last.x - first.x) / (self.range.len() - 1) as f32
        } else {
            px(self.raster.width / self.range.len() as f32)
        };
        let left = first.x - advance;
        let width = px(self.raster.width).min((layout.bounds().right() - left).max(px(1.)));
        let height = width * (self.raster.height / self.raster.width);
        let bounds = Bounds::new(
            point(left, first.y + layout.line_height() / 2. + px(self.offset)),
            size(width, height),
        );
        if window.content_mask().bounds.intersects(&bounds) {
            let _ = window.paint_image(
                bounds,
                bounds,
                Corners::default(),
                self.raster.image.clone(),
                0,
                false,
            );
        }
    }
}

// Treat a formula as a single selectable object and copy its original delimiters.
pub(super) fn selected(text: &str, range: Range<usize>, equations: &[Equation]) -> String {
    let mut output = String::new();
    let mut start = range.start;
    for eq in equations {
        if eq.range.end <= start || eq.range.start >= range.end {
            continue;
        }
        if start < eq.range.start {
            output.push_str(&text[start..eq.range.start]);
        }
        output.push_str(&eq.source);
        start = eq.range.end;
    }
    if start < range.end {
        output.push_str(&text[start..range.end]);
    }
    output
}
