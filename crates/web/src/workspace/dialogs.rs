use super::*;
use gpui_kit::{
    AsyncWindowContext,
    component::{
        WindowExt as _,
        dialog::{Cancel, Dialog, DialogClose, DialogEntrance, DialogFooter},
    },
};
use std::cell::OnceCell;
use web_sys::{HtmlElement, KeyboardEvent};

const OPEN: &str = "data-kit-dialog";

thread_local! {
    static WINDOW: OnceCell<AsyncWindowContext> = const { OnceCell::new() };
}

pub(super) fn install(window: &Window, cx: &App) {
    WINDOW.with(|state| {
        let _ = state.set(window.to_async(cx));
    });
    let browser = crate::browser::window();
    let root = browser.document().unwrap().document_element().unwrap();
    let key = Closure::<dyn Fn(KeyboardEvent)>::new(move |e: KeyboardEvent| {
        // Opening from a native composer does not move browser focus to the Kit.
        if e.key() == "Escape"
            && !e.is_composing()
            && !e.default_prevented()
            && (root.has_attribute(OPEN) || forms::is_open() || forms::inline())
        {
            e.prevent_default();
            if forms::is_open() {
                forms::cancel();
            } else if forms::inline() {
                forms::abandon();
            } else {
                in_window(|window, cx| window.dispatch_action(Box::new(Cancel), cx));
            }
        }
    });
    let _ =
        browser.add_event_listener_with_callback("keydown", key.into_js_value().unchecked_ref());
}

pub(crate) fn in_window(run: impl FnOnce(&mut Window, &mut App) + 'static) {
    wasm_bindgen_futures::spawn_local(async move {
        WINDOW.with(|state| {
            if let Some(window) = state.get() {
                let _ = window.clone().update(run);
            }
        });
    });
}

pub(crate) fn restore_focus(window: &Window, target: Option<HtmlElement>) {
    if let Some(target) = target {
        window.on_next_frame(move |_, _| {
            wasm_bindgen_futures::spawn_local(async move {
                if !forms::is_open() && target.is_connected() {
                    let _ = target.focus();
                }
            });
        });
    }
}

pub(super) fn sync(window: &mut Window, cx: &mut App) -> bool {
    let open = window.has_active_dialog(cx);
    let doc = crate::browser::window().document().unwrap();
    let root = doc.document_element().unwrap();
    if !open
        && root.has_attribute(OPEN)
        && let Some(status) = doc.get_element_by_id("dialog-announcement")
    {
        status.set_text_content(None);
    }
    let _ = root.toggle_attribute_with_force(OPEN, open);
    open
}

pub(super) fn dismiss() {
    super::palette::dismiss();
    in_window(|window, cx| {
        if window.has_active_dialog(cx) {
            window.close_all_dialogs(cx);
        }
    });
}

/// Keep the same frame and focus contrast for browser-backed forms,
/// the command palette and native document previews.
pub(crate) fn surface(dialog: Dialog) -> Dialog {
    dialog
        .entrance(DialogEntrance::None)
        .bg(color(SURFACE))
        .border_color(color(LINE))
        .rounded(px(16.))
        .shadow_xl()
}

pub(crate) fn heading(title: String, glyph: Glyph, danger: bool) -> gpui_kit::Div {
    let (background, foreground) = if danger {
        ((0xffeae9, 0x502e34), (0xb72d35, 0xffa4aa))
    } else {
        (TINT, ACCENT)
    };
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .size(px(38.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(11.))
                .bg(color(background))
                .child(icon(glyph, 20., foreground)),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(18.))
                .line_height(px(24.))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(color(INK))
                .child(title),
        )
}

pub(super) fn notice(title: &str, message: &str) {
    if forms::inline() {
        return super::actions::inspect(title, message);
    }
    let (title, message) = (title.to_owned(), message.to_owned());
    let scope = forms::generation();
    in_window(move |window, cx| {
        if scope != forms::generation() || forms::is_open() {
            return;
        }
        let doc = crate::browser::window().document().unwrap();
        let editor = doc
            .active_element()
            .filter(|el| matches!(el.id().as_str(), "draft" | "side-draft"))
            .map(JsCast::unchecked_into::<HtmlElement>);
        if let Some(status) = doc.get_element_by_id("dialog-announcement") {
            status.set_text_content(Some(&format!("{title}. {message}")));
        }
        if window.has_active_dialog(cx) {
            window.close_dialog(cx);
        }
        window.open_dialog(cx, move |dialog, _, _| {
            let editor = editor.clone();
            surface(dialog)
                .centered()
                .p_5()
                .close_button(false)
                .title(heading(title.clone(), Glyph::Info, false))
                .child(
                    div()
                        .pt_2()
                        .text_size(px(15.))
                        .line_height(px(23.))
                        .text_color(color(INK))
                        .child(message.clone()),
                )
                .footer(
                    DialogFooter::new().child(
                        div().w(px(100.)).child(
                            DialogClose::new().trigger(|button| button.label(tr("Schließen"))),
                        ),
                    ),
                )
                .on_close(move |_, window, _| restore_focus(window, editor.clone()))
        });
    });
}
