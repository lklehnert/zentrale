//! GPUI Kit owns the dialog, header and actions. The body can mount browser
//! controls and documents in its layout slot without opening a second modal.
use super::{element, in_settings, inline, is_open, loading, panel};
use crate::appearance::kit_button;
use crate::browser::window;
use crate::workspace::dialogs::{self, in_window, restore_focus};
use gpui_kit::{
    App, Bounds, FontWeight, Pixels, SharedString, Window,
    assets::IconName,
    canvas,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, WindowExt as _,
        button::ButtonVariants as _,
        dialog::{Dialog, DialogFooter, DialogId},
        switch::Switch,
    },
    div,
    prelude::*,
    px,
};
use std::cell::{Cell, RefCell};
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    HtmlButtonElement, HtmlElement, KeyboardEvent, MutationObserver, MutationObserverInit, js_sys,
};

thread_local! {
    static DIALOG: Cell<Option<DialogId>> = const { Cell::new(None) };
    static OBSERVER: RefCell<Option<MutationObserver>> = const { RefCell::new(None) };
    static TRIGGER: RefCell<Option<HtmlElement>> = const { RefCell::new(None) };
    static FOCUS: RefCell<Option<HtmlElement>> = const { RefCell::new(None) };
}

fn document() -> web_sys::Document {
    window().document().unwrap()
}

fn control(id: &str) -> HtmlElement {
    element(id).unchecked_into()
}

fn place(control: &HtmlElement, bounds: Bounds<Pixels>) {
    let style = control.style();
    for (name, value) in [
        ("left", bounds.origin.x),
        ("top", bounds.origin.y),
        ("width", bounds.size.width),
        ("height", bounds.size.height),
    ] {
        let _ = style.set_property(name, &format!("{}px", f32::from(value)));
    }
}

fn inside() -> bool {
    document()
        .active_element()
        .is_some_and(|node| panel().contains(Some(&node)))
}

fn focus_initial() {
    if !is_open() || inside() {
        return;
    }
    if let Some(target) = FOCUS.take()
        && target.is_connected()
        && target.focus().is_ok()
        && inside()
    {
        return;
    }
    if panel().has_attribute("data-destructive") && !control("dismiss").hidden() {
        let _ = control("dismiss").focus();
        return;
    }
    let inputs = panel()
        .query_selector_all("#controls :is(input,textarea,select):not([disabled],[hidden],[type=radio]:not(:checked))")
        .unwrap();
    let first = (0..inputs.length())
        .filter_map(|index| inputs.item(index))
        .map(JsCast::unchecked_into::<HtmlElement>)
        .find(|node| node.get_bounding_client_rect().height() > 0.);
    let _ = first.unwrap_or_else(|| control("heading")).focus();
}

pub(super) fn focus_on_layout(target: HtmlElement) {
    FOCUS.set(Some(target));
}

pub(super) fn refresh() {
    in_window(|window, _| window.refresh());
}

pub(super) fn return_to_composer() {
    in_window(|window, _| {
        window.refresh();
        restore_focus(
            window,
            document()
                .get_element_by_id("draft")
                .map(JsCast::unchecked_into),
        );
    });
}

pub(super) fn mount() {
    if OBSERVER.with_borrow(Option::is_some) {
        return;
    }
    let host = panel();
    let redraw = Closure::<dyn Fn(js_sys::Array)>::new(|records: js_sys::Array| {
        let changed = records.iter().any(|record| {
            let record: web_sys::MutationRecord = record.unchecked_into();
            let node = record.target();
            let element = node
                .as_ref()
                .and_then(|node| node.dyn_ref::<web_sys::Element>())
                .cloned()
                .or_else(|| node.and_then(|node| node.parent_element()));
            element
                .and_then(|node| node.closest("[data-dom-editor]").ok().flatten())
                .is_none()
        });
        if changed && (is_open() || inline() || in_settings()) {
            refresh();
        }
    });
    let observer = MutationObserver::new(redraw.into_js_value().unchecked_ref()).unwrap();
    let config = MutationObserverInit::new();
    config.set_character_data(true);
    config.set_child_list(true);
    config.set_subtree(true);
    config.set_attribute_filter(&web_sys::js_sys::Array::from_iter(
        [
            "hidden",
            "open",
            "disabled",
            "aria-busy",
            "aria-checked",
            "data-step",
            "data-loading",
            "data-inline",
        ]
        .map(wasm_bindgen::JsValue::from),
    ));
    observer.observe_with_options(&host, &config).unwrap();
    OBSERVER.set(Some(observer));

    let keyboard = Closure::<dyn Fn(KeyboardEvent)>::new(move |event: KeyboardEvent| {
        if event.key() != "Tab"
            || !is_open()
            || inline()
            || in_settings()
            || panel().has_attribute("data-native-body")
            || event.is_composing()
        {
            return;
        }
        let nodes = host
            .query_selector_all("button, input, select, textarea, a[href], summary, [tabindex]")
            .unwrap();
        let items: Vec<HtmlElement> = (0..nodes.length())
            .filter_map(|index| nodes.item(index))
            .map(JsCast::unchecked_into)
            .filter(|node: &HtmlElement| {
                node.tab_index() >= 0
                    && node.get_bounding_client_rect().height() > 0.
                    && !node.has_attribute("disabled")
            })
            .collect();
        let Some((first, last)) = items.first().zip(items.last()) else {
            return;
        };
        let active = document().active_element();
        let current = active
            .as_ref()
            .and_then(|item| item.dyn_ref::<HtmlElement>());
        let next = if event.shift_key() && current == Some(first) {
            last
        } else if !event.shift_key() && current == Some(last) || !inside() {
            first
        } else {
            return;
        };
        event.prevent_default();
        let _ = next.focus();
    });
    let _ = window()
        .add_event_listener_with_callback("keydown", keyboard.into_js_value().unchecked_ref());
}

pub(super) fn show() {
    in_window(|window, cx| {
        if !is_open() {
            return;
        }
        if document()
            .body()
            .is_some_and(|body| body.class_list().contains("login"))
        {
            window.refresh();
            return;
        }
        if DIALOG.get().is_none() {
            TRIGGER.set(
                document()
                    .active_element()
                    .filter(|node| !panel().contains(Some(node)))
                    .map(JsCast::unchecked_into),
            );
            let id = window.open_dialog(cx, view);
            DIALOG.set(Some(id));
        } else {
            window.refresh();
        }
    });
}

pub(super) fn hide() {
    FOCUS.take();
    if let Some(id) = DIALOG.take() {
        let trigger = TRIGGER.take();
        in_window(move |window, cx| {
            window.close_dialog_by_id(id, cx);
            restore_focus(window, trigger);
        });
    }
}

fn action(id: &'static str) -> impl IntoElement {
    let control: HtmlButtonElement = element(id).unchecked_into();
    let label = SharedString::from(control.text_content().unwrap_or_default());
    let aria = control
        .get_attribute("aria-label")
        .map(SharedString::from)
        .unwrap_or_else(|| label.clone());
    let checked = control.get_attribute("aria-checked");
    let primary = id == "apply";
    let modal = panel().has_attribute("data-modal");
    let danger = primary && panel().has_attribute("data-destructive");
    let secondary = id == "dismiss" && (in_settings() || modal);
    let busy = primary && element("fields").has_attribute("aria-busy");
    let disabled = control.disabled();
    let node = control.clone();
    let widget = if let Some(checked) = checked {
        Switch::new(id)
            .when(!disabled, |switch| switch.cursor_pointer())
            .label(label)
            .accessibility_label(aria)
            .checked(checked == "true")
            .disabled(disabled)
            .on_change(move |_, _, _| node.click())
            .into_any_element()
    } else {
        kit_button(id)
            .h(px(crate::appearance::CONTROL_HEIGHT))
            .when(modal, |b| b.h(px(40.)).rounded_lg().px_3())
            .when(primary && !danger, |b| b.primary())
            .when(danger, |b| b.danger())
            .when(secondary, |b| b.outline())
            .when(!primary && !secondary, |b| b.ghost())
            .when(id == "close-panel", |b| {
                let glyph = if in_settings() || panel().has_attribute("data-parent") {
                    IconName::ArrowLeft
                } else {
                    IconName::X
                };
                let size = px(if inline() { 28. } else { 40. });
                b.w(size)
                    .h(size)
                    .p_0()
                    .icon(Icon::new(glyph).with_size(px(20.)))
            })
            .when(id != "close-panel", |b| b.label(label))
            .accessibility_label(aria)
            .disabled(disabled)
            .when(disabled || busy, |button| button.cursor_default())
            .loading(busy)
            .on_click(move |_, _, _| super::native::activate(&node))
            .into_any_element()
    };
    div().id(id).relative().child(widget).child(
        canvas(move |bounds, _, _| place(&control, bounds), |_, _, _, _| {})
            .absolute()
            .inset_0(),
    )
}

pub(crate) fn inline_view(width: f32, viewport_height: f32) -> impl IntoElement {
    use crate::appearance::{LINE, MUTED, SURFACE};
    use crate::browser::label;
    let theme = crate::appearance::current();
    let color = |tone| gpui_kit::rgb(theme.color(tone));
    let compact = is_open() && element("controls").has_attribute("data-command-picker");
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .border_1()
        .border_color(color(LINE))
        .bg(color(SURFACE))
        .when(compact, |surface| surface.rounded_md().p_1())
        .when(!compact, |surface| surface.rounded_lg().p_3().gap_2())
        .when(loading() && !is_open(), |surface| {
            surface.child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .text_color(color(MUTED))
                    .child(label("Wird geladen …"))
                    .child(
                        kit_button("cancel-command")
                            .ghost()
                            .small()
                            .label(label("Abbrechen"))
                            .on_click(|_, _, _| super::abandon()),
                    ),
            )
        })
        .when(is_open(), |surface| {
            surface
                .when(!compact, |surface| {
                    surface.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(element("heading").text_content().unwrap_or_default()),
                            )
                            .child(action("close-panel")),
                    )
                })
                .child(body(
                    px((width - if compact { 10. } else { 26. }).max(40.)),
                    Some(px((viewport_height * 0.48).max(64.))),
                ))
                .when(compact, |surface| {
                    surface.child(
                        div()
                            .absolute()
                            .top(px(7.))
                            .right(px(8.))
                            .child(action("close-panel")),
                    )
                })
                .when(
                    !control("previous").hidden() || !control("apply").hidden(),
                    |surface| {
                        surface.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .when(!control("previous").hidden(), |row| {
                                    row.child(action("previous"))
                                })
                                .child(div().flex_1())
                                .when(!control("apply").hidden(), |row| row.child(action("apply"))),
                        )
                    },
                )
        })
}

pub(crate) fn settings_view(width: f32, section: &str, tab: Option<&str>) -> impl IntoElement {
    use crate::appearance::LINE;
    use crate::browser::label;
    use crate::workspace::color;

    let open = is_open();
    let title = element("heading").text_content().unwrap_or_default();
    let back = !control("close-panel").hidden();
    let header = back || (title != section && tab != Some(title.as_str()));
    let actions = open
        && ["previous", "dismiss", "apply"]
            .iter()
            .any(|id| !control(id).hidden());
    div()
        .w_full()
        .flex()
        .flex_col()
        .min_h_0()
        .flex_shrink_1()
        .gap_3()
        .when(!open, |surface| surface.child(label("Wird geladen …")))
        .when(open, |surface| {
            surface
                .when(header, |surface| {
                    surface.child(
                        div()
                            .flex_shrink_0()
                            .pb_2()
                            .border_b_1()
                            .border_color(color(LINE))
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(back, |row| row.child(action("close-panel")))
                            .child(
                                div()
                                    .id("settings-form-title")
                                    .flex_1()
                                    .min_w_0()
                                    .role(gpui_kit::Role::Heading)
                                    .aria_level(2)
                                    .text_size(px(23.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            ),
                    )
                })
                .child(body(px(width), None))
                .when(actions, |surface| {
                    surface.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_end()
                            .flex_shrink_0()
                            .items_center()
                            .gap_2()
                            .pt_2()
                            .border_t_1()
                            .border_color(color(LINE))
                            .when(!control("previous").hidden(), |row| {
                                row.child(action("previous"))
                            })
                            .child(div().flex_1())
                            .when(!control("dismiss").hidden(), |row| {
                                row.child(action("dismiss"))
                            })
                            .when(!control("apply").hidden(), |row| row.child(action("apply"))),
                    )
                })
        })
}

fn body(width: Pixels, room: Option<Pixels>) -> impl IntoElement {
    if super::native::available() {
        return super::native::Body { room }.into_any_element();
    }
    super::native::reset();
    let content = control("panel-content");
    let style = content.style();
    let _ = style.set_property("width", &format!("{}px", f32::from(width)));
    if let Some(room) = room {
        let _ = style.set_property(
            "--preview-height",
            &format!("{}px", f32::from(room - px(6.))),
        );
    } else {
        let _ = style.remove_property("--preview-height");
    }
    let fields = control("controls").get_bounding_client_rect().height() as f32;
    let status = panel()
        .query_selector(".panel-status")
        .unwrap()
        .unwrap()
        .get_bounding_client_rect()
        .height() as f32;
    let height = px((fields + status).ceil());
    canvas(
        move |bounds, _, _| {
            place(&content, bounds);
            if !panel().has_attribute("data-positioned") {
                let _ = panel().set_attribute("data-positioned", "");
                spawn_local(async { focus_initial() });
            }
        },
        |_, _, _, _| {},
    )
    .w_full()
    .min_h_0()
    .flex_shrink_1()
    .h(room.map_or(height, |limit| height.min(limit)))
    .into_any_element()
}

pub(crate) fn login_view(width: f32, height: f32) -> impl IntoElement {
    use crate::{
        appearance::{LINE, SURFACE},
        workspace::color,
    };

    let width = px(440_f32.min((width - 32.).max(64.)));
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .when(is_open(), |page| {
            page.child(
                div()
                    .w(width)
                    .max_h(px((height - 72.).max(128.)))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .rounded(px(9.))
                    .border_1()
                    .border_color(color(LINE))
                    .bg(color(SURFACE))
                    .shadow_lg()
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::BOLD)
                            .child(element("heading").text_content().unwrap_or_default()),
                    )
                    .child(body(width - px(34.), Some(px((height - 178.).max(48.)))))
                    .when(!control("apply").hidden(), |card| {
                        card.child(div().flex().justify_end().child(action("apply")))
                    }),
            )
        })
}

fn view(dialog: Dialog, window: &mut Window, cx: &mut App) -> Dialog {
    if !is_open() {
        return dialog;
    }
    let host = panel();
    let danger = host.has_attribute("data-destructive");
    let controls = element("controls");
    let op = controls.get_attribute("data-operation").unwrap_or_default();
    let glyph = if danger {
        IconName::Trash
    } else if !element("problem")
        .text_content()
        .unwrap_or_default()
        .is_empty()
    {
        IconName::CircleAlert
    } else {
        match op.as_str() {
            "saveMachineConfiguration" | "testMachine" => IconName::Server,
            "savePoolConfiguration" | "setModelPresetPolicy" | "setPersonalModelDefaults" => {
                IconName::Layers
            }
            "updateShortChatMemory" => IconName::Brain,
            "saveModelServer" | "beginChatGptLogin" => IconName::Link,
            "savePersonalProvider" => IconName::Key,
            "configureGitConnection" => IconName::GitFork,
            "saveUser" => IconName::User,
            _ if controls
                .query_selector("input[type=password]")
                .unwrap()
                .is_some() =>
            {
                IconName::Lock
            }
            _ if controls
                .query_selector("select, input, textarea")
                .unwrap()
                .is_some() =>
            {
                IconName::Pencil
            }
            _ => IconName::Info,
        }
    };
    let width = if host
        .query_selector(".pool-config-editor")
        .unwrap()
        .is_some()
    {
        960.
    } else if host
        .query_selector(".preview, .git-review, textarea[name=yaml]")
        .unwrap()
        .is_some()
    {
        1440.
    } else if host
        .query_selector("select[size], fieldset[data-page], input[name='appendMachine.id']")
        .unwrap()
        .is_some()
    {
        624.
    } else if danger {
        476.
    } else {
        544.
    };
    let margin = cx.theme().spacing_tokens().lg;
    let width = px(width).min((window.viewport_size().width - margin * 2.).max(px(64.)));
    let viewport = window.visual_viewport_bounds();
    let close = !control("close-panel").hidden();
    let previous = !control("previous").hidden();
    let dismiss = !control("dismiss").hidden();
    let apply = !control("apply").hidden();
    let footer = previous || dismiss || apply;
    let padding = if width < px(440.) { px(14.) } else { px(21.) };
    let room =
        (viewport.size.height - margin * 2. - padding * 2. - px(if footer { 132. } else { 68. }))
            .max(px(40.));
    let title = element("heading").text_content().unwrap_or_default();
    let title = div()
        .flex()
        .gap_3()
        .items_center()
        .child(
            div()
                .min_w_0()
                .flex_1()
                .child(dialogs::heading(title, glyph, danger)),
        )
        .when(close, |row| row.child(action("close-panel")));
    dialogs::surface(dialog)
        .p(padding)
        .title(title)
        .width(width)
        .when(viewport.size.height < window.viewport_size().height, |d| {
            d.margin_top(viewport.origin.y + px(12.))
        })
        .when(viewport.size.height >= window.viewport_size().height, |d| {
            d.centered()
        })
        .overlay_closable(false)
        .close_button(false)
        .on_ok(|_, _, _| false)
        .on_cancel(|_, _, _| {
            super::cancel();
            false
        })
        .child(body(width - padding * 2. - px(2.), Some(room)))
        .when(footer, |d| {
            d.footer(
                DialogFooter::new()
                    .flex_wrap()
                    .items_center()
                    .border_t_1()
                    .border_color(crate::workspace::color(crate::appearance::LINE))
                    .pt_3()
                    .when(previous, |row| {
                        row.child(action("previous")).child(div().flex_1())
                    })
                    .when(dismiss, |row| row.child(action("dismiss")))
                    .when(apply, |row| row.child(action("apply"))),
            )
        })
}
