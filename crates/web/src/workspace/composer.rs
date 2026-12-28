use super::*;
use gpui_kit::{
    canvas,
    component::{
        Icon,
        button::Button,
        group_box::{GroupBox, GroupBoxVariants as _},
        toolbar::Toolbar,
    },
};

pub(super) const RADIUS: f32 = 16.;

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

pub(super) fn surface(
    id: &'static str,
    field: &'static str,
    width: f32,
    background: Tone,
    toolbar: Toolbar,
) -> GroupBox {
    let document = crate::browser::window().document().unwrap();
    let input: web_sys::HtmlElement = document.get_element_by_id(field).unwrap().unchecked_into();
    let field_style = input.style();
    let previous_height = field_style.get_property_value("height").unwrap_or_default();
    let previous_scroll = input.scroll_top();
    let _ = field_style.set_property("width", &format!("{}px", width.max(0.)));
    let _ = field_style.set_property("height", "0px");
    let height = (input.scroll_height() as f32).clamp(33., 138.);
    let _ = field_style.set_property("height", &previous_height);
    input.set_scroll_top(previous_scroll);
    let focused = input.matches(":focus-visible").unwrap_or(false);
    let style = div()
        .p_0()
        .gap_0()
        .rounded(px(RADIUS))
        .bg(color(background))
        .when(focused, |frame| frame.border_color(color(ACCENT)))
        .style()
        .clone();
    GroupBox::new()
        .id(id)
        .outline()
        .flex_shrink_0()
        .content_style(style)
        .child(div().h(px(height)).child(browser_slot(field)))
        .child(toolbar)
}

pub(super) fn toolbar(id: &'static str) -> Toolbar {
    Toolbar::new(id).w_full().h(px(38.)).gap_1().px_1p5()
}

pub(super) fn send(
    label: &'static str,
    glyph: Glyph,
    enabled: bool,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> Button {
    control(label, cx, click)
        .primary()
        .size(px(32.))
        .ml_1()
        .p_0()
        .rounded(px(16.))
        .icon(Icon::new(glyph).with_size(px(17.)))
        .disabled(!enabled)
        .when(!enabled, |button| button.cursor_default())
        .tooltip(label)
        .accessibility_label(label)
}
