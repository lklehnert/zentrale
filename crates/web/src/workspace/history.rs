//! Keep the last page's first message at the same viewport position when a
//! preceding page arrives, including when that message is in a tool group.
use super::*;
use gpui_kit::{
    Bounds, Div, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels,
    Position, Style, canvas, size,
};
use std::cell::Cell;

#[derive(Default)]
pub(super) struct Pager {
    pub loading: bool,
    pub failed: bool,
    oldest_top: Rc<Cell<Option<Pixels>>>,
    restore: Option<(String, Pixels)>,
}

impl Pager {
    pub fn preserve(&mut self, oldest: String) {
        self.restore = self.oldest_top.get().map(|top| (oldest, top));
    }

    pub fn layout(&mut self, oldest: &str) -> Layout {
        Layout {
            oldest: oldest.to_owned(),
            oldest_top: self.oldest_top.clone(),
            oldest_marker: Marker::default(),
            restore: self.restore.take(),
            restore_marker: Marker::default(),
        }
    }
}

pub(super) struct Layout {
    oldest: String,
    oldest_top: Rc<Cell<Option<Pixels>>>,
    oldest_marker: Marker,
    restore: Option<(String, Pixels)>,
    restore_marker: Marker,
}

impl Layout {
    pub fn marker(&self, id: &str) -> Option<Marker> {
        if id == self.oldest {
            Some(self.oldest_marker.clone())
        } else if self
            .restore
            .as_ref()
            .is_some_and(|(anchor, _)| id == anchor)
        {
            Some(self.restore_marker.clone())
        } else {
            None
        }
    }

    pub fn viewport(self, scroll: ScrollHandle, content: impl IntoElement) -> Div {
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            // This sibling is prepainted before the scroll view. Taffy has
            // already measured the new rows, but no scroll offset is applied.
            .child(
                canvas(
                    move |bounds, window, _| {
                        let relative_top =
                            |window: &mut Window, id| window.layout_bounds(id).top() - bounds.top();
                        self.oldest_top.set(
                            self.oldest_marker
                                .0
                                .get()
                                .map(|id| relative_top(window, id)),
                        );
                        if let Some((_, previous_top)) = self.restore
                            && let Some(id) = self.restore_marker.0.get()
                        {
                            let mut offset = scroll.offset();
                            offset.y += previous_top - relative_top(window, id);
                            scroll.set_offset(offset);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size(px(0.)),
            )
            .child(content)
    }
}

#[derive(Clone, Default)]
pub(super) struct Marker(Rc<Cell<Option<LayoutId>>>);

impl Element for Marker {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style {
            position: Position::Absolute,
            size: size(px(0.).into(), px(0.).into()),
            ..Style::default()
        };
        style.inset.top = px(0.).into();
        let layout = window.request_layout(style, [], cx);
        self.0.set(Some(layout));
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}
