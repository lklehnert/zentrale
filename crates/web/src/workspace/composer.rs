use super::*;
use gpui_kit::{
    canvas,
    component::{
        group_box::{GroupBox, GroupBoxVariants as _},
        toolbar::Toolbar,
    },
};

// The browser owns text entry and file selection. GPUI lays out their slots.
pub(super) fn browser_slot(id: &'static str) -> impl IntoElement {
    canvas(
        move |bounds, _, _| {
            let element = crate::browser::window()
                .document()
                .unwrap()
                .get_element_by_id(id)
                .unwrap()
                .unchecked_into::<web_sys::HtmlElement>();
            let style = element.style();
            for (name, value) in [
                ("left", bounds.origin.x),
                ("top", bounds.origin.y),
                ("width", bounds.size.width),
                ("height", bounds.size.height),
            ] {
                let _ = style.set_property(name, &format!("{}px", f32::from(value)));
            }
        },
        |_, _, _, _| {},
    )
    .size_full()
}

pub(super) fn surface(id: &'static str, field: &'static str, toolbar: Toolbar) -> GroupBox {
    let style = div().p_0().gap_0().rounded(px(18.)).style().clone();
    GroupBox::new()
        .id(id)
        .outline()
        .flex_shrink_0()
        .content_style(style)
        .child(div().h(px(60.)).child(browser_slot(field)))
        .child(toolbar)
}

pub(super) fn toolbar(id: &'static str) -> Toolbar {
    Toolbar::new(id).w_full().h(px(46.)).gap_1().px_2()
}
