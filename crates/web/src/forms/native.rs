//! GPUI presentation of the controls used by the shared form and picker.
//! The browser form remains the submission and constraint-validation backing.
use super::{element, panel};
use crate::appearance::{ACCENT, CODE, INK, LINE, MUTED, TINT, Tone, kit_button};
use crate::workspace::{
    color, explained_label, settings_list_row, settings_row_actions, settings_row_description,
};
use gpui_kit::{
    AnyElement, App, Entity, Focusable, FontWeight, IntoElement, Pixels, RenderOnce, ScrollHandle,
    SharedString, Subscription, Window,
    assets::IconName as Glyph,
    base::input::{InputBaseState, InputModeKind},
    component::{
        Disableable as _, Icon, Sizable as _,
        button::{ButtonCustomVariant, ButtonVariants as _},
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        searchable_list::SearchableListItem,
        select::{Select, SelectEvent, SelectState},
    },
    div,
    prelude::*,
    px, svg,
};
use std::{
    cell::Cell,
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};
use wasm_bindgen::JsCast;
use web_sys::{
    Element, Event, HtmlButtonElement, HtmlInputElement, HtmlSelectElement, HtmlTextAreaElement,
    KeyboardEvent, KeyboardEventInit,
};

thread_local! {
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
    static FOCUS: Cell<Option<u64>> = const { Cell::new(None) };
}

fn id(node: &Element) -> u64 {
    if let Some(id) = node
        .get_attribute("data-gpui-id")
        .and_then(|id| id.parse().ok())
    {
        return id;
    }
    let id = NEXT_ID.get() + 1;
    NEXT_ID.set(id);
    let _ = node.set_attribute("data-gpui-id", &id.to_string());
    id
}

fn disabled(node: &Element) -> bool {
    node.matches(":disabled").unwrap_or(false) || node.closest("[inert]").ok().flatten().is_some()
}

fn emit(node: &Element, kind: &str) {
    let init = web_sys::EventInit::new();
    init.set_bubbles(true);
    let _ = node.dispatch_event(&Event::new_with_event_init_dict(kind, &init).unwrap());
    super::kit::refresh();
}

pub(super) fn focus(node: &Element) -> bool {
    if !panel().has_attribute("data-native-body") {
        return false;
    }
    FOCUS.set(Some(id(node)));
    super::kit::refresh();
    true
}

pub(super) fn reset() {
    FOCUS.take();
    let _ = panel().remove_attribute("data-native-body");
}

pub(super) fn available() -> bool {
    let controls = element("controls");
    let login = super::window()
        .document()
        .and_then(|doc| doc.body())
        .is_some_and(|body| body.class_list().contains("login"));
    (login || super::in_settings() || (super::inline() && controls.has_attribute("data-command-picker")))
        && controls.query_selector("canvas, iframe, img, video, audio, object, table, input[type=file], input[type=date], svg:not([data-icon] *)")
            .is_ok_and(|node| node.is_none())
}

fn submit() {
    activate(&element("apply").unchecked_into::<HtmlButtonElement>());
}

fn validation_message(node: &Element) -> String {
    let Some(input) = node.dyn_ref::<HtmlInputElement>() else {
        return super::label(if node.tag_name() == "SELECT" {
            "Bitte eine Option auswählen."
        } else {
            "Bitte dieses Feld ausfüllen."
        })
        .into();
    };
    let validity = input.validity();
    if validity.custom_error()
        && let Ok(message) = input.validation_message()
    {
        return message;
    }
    if validity.range_underflow() {
        return format!(
            "{} {}",
            super::label("Kleinster zulässiger Wert"),
            input.min()
        );
    }
    if validity.range_overflow() {
        return format!(
            "{} {}",
            super::label("Größter zulässiger Wert"),
            input.max()
        );
    }
    let message = if validity.value_missing() {
        "Bitte dieses Feld ausfüllen."
    } else {
        match input.type_().as_str() {
            "email" => "Bitte eine gültige E-Mail-Adresse eingeben.",
            "url" => "Bitte eine gültige URL eingeben.",
            "number" => "Bitte eine zulässige Zahl eingeben.",
            _ => "Bitte den eingegebenen Wert prüfen.",
        }
    };
    super::label(message).into()
}

pub(super) fn activate(button: &HtmlButtonElement) {
    if panel().has_attribute("data-native-body")
        && button.type_() == "submit"
        && let Ok(Some(invalid)) = element("controls").query_selector(":invalid:not(:disabled)")
    {
        element("problem").set_text_content(Some(&validation_message(&invalid)));
        focus(&invalid);
        return;
    }
    button.click();
}

fn picker_key(node: &Element, key: &str) {
    let init = KeyboardEventInit::new();
    init.set_key(key);
    let _ = node.dispatch_event(
        &KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init).unwrap(),
    );
}

fn children(node: &Element) -> impl Iterator<Item = Element> {
    let items = node.children();
    (0..items.length()).filter_map(move |i| items.item(i))
}

fn direct_text(node: &Element) -> String {
    let items = node.child_nodes();
    (0..items.length())
        .filter_map(|i| items.item(i))
        .filter(|child| child.node_type() == 3)
        .filter_map(|child| child.text_content())
        .collect::<String>()
        .trim()
        .to_owned()
}

fn explained_subtitle(node: &Element) -> AnyElement {
    let nodes = node.child_nodes();
    let parts = (0..nodes.length()).filter_map(|index| {
        let part = nodes.item(index)?;
        if let Some(term) = part.dyn_ref::<Element>()
            && term.class_list().contains("explained-term")
        {
            let help = term
                .get_attribute("aria-description")
                .map(SharedString::from);
            return Some((direct_text(term).into(), help));
        }
        part.text_content().map(|text| (text.into(), None))
    });
    div()
        .id(("form-explained-subtitle", id(node)))
        .min_w_0()
        .child(explained_label(parts, MUTED, 12.).flex_wrap())
        .into_any_element()
}

#[derive(IntoElement)]
pub(super) struct Body {
    pub room: Option<Pixels>,
}

impl RenderOnce for Body {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let controls = element("controls");
        let first = controls.query_selector("input:not([type=hidden],[hidden],[disabled],[hidden] *), textarea:not([disabled],[hidden] *), select:not([hidden],[disabled],[hidden] *)")
            .ok().flatten();
        if !panel().has_attribute("data-native-body") || !panel().has_attribute("data-positioned") {
            if let Some(first) = first {
                FOCUS.set(Some(id(&first)));
            }
            let _ = panel().set_attribute("data-positioned", "");
        }
        let _ = panel().set_attribute("data-native-body", "");
        let body = div()
            .id("native-form-body")
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .gap_2()
            .when_some(self.room, |d, limit| d.max_h(limit))
            .when(self.room.is_some() || super::in_settings(), |d| {
                d.min_h_0().flex_shrink_1().overflow_y_scroll()
            })
            .children(children(&controls).filter_map(|node| render(node, window, cx)));
        ["problem", "feedback", "progress"]
            .into_iter()
            .fold(body, |body, name| {
                let value = panel()
                    .query_selector(&format!("#{name}"))
                    .ok()
                    .flatten()
                    .and_then(|node| node.text_content())
                    .unwrap_or_default();
                body.when(!value.is_empty(), |d| {
                    d.child(
                        div()
                            .text_sm()
                            .text_color(color(if name == "problem" {
                                (0x9b4424, 0xffac99)
                            } else {
                                MUTED
                            }))
                            .child(value),
                    )
                })
            })
    }
}

fn render(node: Element, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if node.has_attribute("hidden") {
        return None;
    }
    let tag = node.tag_name();
    let text = node.text_content().unwrap_or_default();
    let view = match tag.as_str() {
        "LABEL" => {
            let mut caption = direct_text(&node);
            if caption.is_empty() {
                caption = node
                    .query_selector("span")
                    .ok()
                    .flatten()
                    .and_then(|span| span.text_content())
                    .unwrap_or_default();
            }
            let control = children(&node).find(|child| {
                matches!(child.tag_name().as_str(), "INPUT" | "SELECT" | "TEXTAREA")
                    && !child.has_attribute("hidden")
            });
            if let Some(control) = control {
                if control.get_attribute("type").as_deref() == Some("checkbox") {
                    return Some(check(control, caption));
                }
                let focus_label = caption.clone();
                let control = match control.tag_name().as_str() {
                    "INPUT" if control.get_attribute("type").as_deref() == Some("hidden") => {
                        return Some(div().text_sm().child(caption).into_any_element());
                    }
                    "INPUT" | "TEXTAREA" => input(control, focus_label, window, cx),
                    "SELECT" => select(control, focus_label, window, cx),
                    _ => return None,
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when(
                        node.closest("[data-command-picker]")
                            .ok()
                            .flatten()
                            .is_some(),
                        |d| d.pr(px(30.)),
                    )
                    .when(
                        !caption.is_empty()
                            && node
                                .closest("[data-command-picker]")
                                .ok()
                                .flatten()
                                .is_none(),
                        |d| d.child(div().text_sm().child(caption)),
                    )
                    .child(control)
            } else if caption.is_empty() {
                return None;
            } else {
                div().text_sm().child(caption)
            }
        }
        "BUTTON" => return Some(button(node, text)),
        "A" => {
            let anchor = node.unchecked_into::<web_sys::HtmlAnchorElement>();
            return Some(
                kit_button(("form-link", id(&anchor)))
                    .link()
                    .label(text)
                    .on_click(move |_, _, _| anchor.click())
                    .into_any_element(),
            );
        }
        "P" | "OUTPUT" => div().text_sm().text_color(color(MUTED)).child(text),
        "SMALL" if children(&node).any(|part| part.class_list().contains("explained-term")) => {
            return Some(explained_subtitle(&node));
        }
        "SMALL" => div().text_xs().text_color(color(MUTED)).child(text),
        "H2" | "H3" => {
            return Some(
                div()
                    .id(("form-heading", id(&node)))
                    .role(gpui_kit::Role::Heading)
                    .aria_level(if tag == "H2" { 2 } else { 3 })
                    .text_base()
                    .font_weight(FontWeight::BOLD)
                    .child(text)
                    .into_any_element(),
            );
        }
        "STRONG" | "LEGEND" => div()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(text),
        "DETAILS" => {
            let expanded = node.has_attribute("open");
            let summary = node
                .first_element_child()
                .filter(|child| child.tag_name() == "SUMMARY")?;
            let title = summary.text_content().unwrap_or_default();
            let caret = if expanded {
                Glyph::ChevronDown
            } else {
                Glyph::ChevronRight
            };
            let disclosure = kit_button(("form-details", id(&node)))
                .small()
                .w_full()
                .h(px(crate::appearance::CONTROL_HEIGHT))
                .custom(
                    ButtonCustomVariant::new(cx)
                        .hover(color(CODE).into())
                        .active(color(LINE).into()),
                )
                .aria_expanded(expanded)
                .accessibility_label(title.clone())
                .disabled(disabled(&node))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(Icon::new(caret).with_size(px(14.)).text_color(color(MUTED)))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        ),
                )
                .on_click({
                    let node = node.clone();
                    move |_, window, _| {
                        let _ = node.toggle_attribute("open");
                        window.refresh();
                    }
                });
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(disclosure)
                .when(expanded, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .ml_3()
                            .pl_3()
                            .border_l_1()
                            .border_color(color(LINE))
                            .children(
                                children(&node)
                                    .skip(1)
                                    .filter_map(|child| render(child, window, cx)),
                            ),
                    )
                })
        }
        "DIV" if node.class_list().contains("command-options") => {
            return Some(options(node, window, cx));
        }
        "ARTICLE" if node.class_list().contains("connection-row") => {
            let header = node.first_element_child()?;
            settings_list_row()
                .when(super::in_settings(), |d| d.flex_wrap().py_2())
                .children(children(&header).filter_map(|child| render(child, window, cx)))
        }
        "DIV" if node.class_list().contains("row-description") => settings_row_description()
            .when(super::in_settings(), |d| {
                d.min_w(px(174.)).max_w_full().gap_1()
            })
            .children(children(&node).filter_map(|child| render(child, window, cx))),
        "DIV" if node.class_list().contains("connection-row-actions") => settings_row_actions()
            .when(super::in_settings(), |d| d.max_w_full().flex_wrap())
            .children(children(&node).filter_map(|child| render(child, window, cx))),
        "DIV" | "SECTION" | "ARTICLE" | "HEADER" | "FIELDSET" | "SPAN" => {
            let model_row = node.class_list().contains("model-release");
            let actions = node
                .matches(".actions, [class$='-actions'], header")
                .unwrap_or(false)
                || model_row;
            let row = node.class_list().contains("settings-row") || model_row;
            let caption = direct_text(&node);
            div()
                .flex()
                .min_w_0()
                .gap_2()
                .when(!actions, |d| d.flex_col())
                .when(actions, |d| d.flex_wrap().items_center())
                .when(tag == "HEADER" || model_row, |d| d.justify_between())
                .when(row, |d| {
                    d.pb_2()
                        .border_b_1()
                        .border_color(color(crate::appearance::LINE))
                })
                .when(!caption.is_empty(), |d| d.child(caption))
                .children(children(&node).filter_map(|child| render(child, window, cx)))
        }
        _ => return None,
    };
    Some(view.into_any_element())
}

struct TextField<M: InputModeKind> {
    state: Entity<InputBaseState<M>>,
    _events: Subscription,
}

fn field_value(node: &Element) -> String {
    node.dyn_ref::<HtmlInputElement>()
        .map(HtmlInputElement::value)
        .or_else(|| {
            node.dyn_ref::<HtmlTextAreaElement>()
                .map(HtmlTextAreaElement::value)
        })
        .unwrap_or_default()
}

fn text_state<M: InputModeKind>(
    node: &Element,
    enter: Option<fn(&Element)>,
    window: &mut Window,
    cx: &mut App,
    initialize: impl FnOnce(&mut Window, &mut gpui_kit::Context<InputBaseState<M>>) -> InputBaseState<M>,
) -> Entity<InputBaseState<M>> {
    let key = id(node);
    let value = field_value(node);
    let text = window.use_keyed_state(("form-text", key), cx, |window, cx| {
        let state = cx.new(|cx| {
            initialize(window, cx)
                .default_value(value.clone())
                .placeholder(node.get_attribute("placeholder").unwrap_or_default())
        });
        let backing = node.clone();
        let events =
            window.subscribe(
                &state,
                cx,
                move |state, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        let value = state.read(cx).value();
                        if let Some(input) = backing.dyn_ref::<HtmlInputElement>() {
                            input.set_value(&value);
                        } else if let Some(input) = backing.dyn_ref::<HtmlTextAreaElement>() {
                            input.set_value(&value);
                        }
                        emit(&backing, "input");
                    }
                    InputEvent::PressEnter { .. } => {
                        if let Some(enter) = enter {
                            enter(&backing);
                        }
                    }
                    InputEvent::Focus => {
                        let _ = backing.set_attribute("data-gpui-focused", "");
                    }
                    InputEvent::Blur => {
                        let _ = backing.remove_attribute("data-gpui-focused");
                    }
                },
            );
        TextField {
            state,
            _events: events,
        }
    });
    let state = text.read(cx).state.clone();
    if state.read(cx).value() != value {
        state.update(cx, |state, cx| state.set_value(value, window, cx));
    }
    if FOCUS.get() == Some(key) {
        FOCUS.take();
        let handle = state.read(cx).focus_handle(cx);
        window.on_next_frame(move |window, cx| handle.focus(window, cx));
    }
    state
}

fn input(node: Element, caption: String, window: &mut Window, cx: &mut App) -> AnyElement {
    let caption = node
        .get_attribute("aria-label")
        .filter(|s| !s.is_empty())
        .unwrap_or(caption);
    let inactive = disabled(&node);
    let readonly = node.has_attribute("readonly");
    if node.tag_name() == "TEXTAREA" {
        let rows = node
            .get_attribute("rows")
            .and_then(|r| r.parse().ok())
            .unwrap_or(3);
        let state = text_state(&node, None, window, cx, |window, cx| {
            TextareaState::new(window, cx).rows(rows)
        });
        return Textarea::new(&state)
            .disabled(inactive)
            .readonly(readonly)
            .aria_label(caption)
            .w_full()
            .into_any_element();
    }

    let picker = node.get_attribute("role").as_deref() == Some("combobox");
    let masked = node.get_attribute("type").as_deref() == Some("password");
    let enter: fn(&Element) = if picker {
        |node| {
            picker_key(node, "Enter");
            super::kit::refresh();
        }
    } else {
        |node| {
            if !node.has_attribute("readonly") {
                submit();
            }
        }
    };
    let state = text_state(&node, Some(enter), window, cx, |window, cx| {
        InputState::new(window, cx).masked(masked)
    });
    let input = Input::new(&state)
        .w_full()
        .small()
        .min_h(px(crate::appearance::INPUT_HEIGHT))
        .disabled(inactive)
        .readonly(readonly)
        .aria_label(caption);
    div()
        .id(("form-field", id(&node)))
        .child(input)
        .when(picker, |input| {
            input.on_key_down(move |event, window, cx| {
                let key = match event.keystroke.key.as_str() {
                    "up" => "ArrowUp",
                    "down" => "ArrowDown",
                    _ => return,
                };
                picker_key(&node, key);
                window.refresh();
                cx.stop_propagation();
            })
        })
        .into_any_element()
}

fn check(node: Element, title: String) -> AnyElement {
    let input = node.unchecked_into::<HtmlInputElement>();
    Checkbox::new(("form-check", id(&input)))
        .label(title)
        .checked(input.checked())
        .disabled(disabled(&input))
        .on_click(move |checked, _, _| {
            input.set_checked(*checked);
            emit(&input, "input");
            emit(&input, "change");
        })
        .into_any_element()
}

#[derive(Clone, PartialEq, Hash)]
struct Choice(i32, SharedString);

impl SearchableListItem for Choice {
    type Value = i32;

    fn title(&self) -> SharedString {
        self.1.clone()
    }
    fn value(&self) -> &i32 {
        &self.0
    }
}

struct SelectField {
    state: Entity<SelectState<Vec<Choice>>>,
    _events: Subscription,
}

fn select(node: Element, title: String, window: &mut Window, cx: &mut App) -> AnyElement {
    let select = node.unchecked_into::<HtmlSelectElement>();
    let key = id(&select);
    let choices: Vec<_> = (0..select.length())
        .filter_map(|i| {
            select
                .item(i)
                .filter(|item| !item.has_attribute("hidden") && !item.has_attribute("disabled"))
                .map(|item| Choice(i as i32, item.text_content().unwrap_or_default().into()))
        })
        .collect();
    let mut hash = DefaultHasher::new();
    key.hash(&mut hash);
    choices.hash(&mut hash);
    let field = window.use_keyed_state(("form-select", hash.finish()), cx, |window, cx| {
        let selected = choices
            .iter()
            .position(|choice| choice.0 == select.selected_index())
            .map(gpui_kit::component::IndexPath::new);
        let state = cx.new(|cx| SelectState::new(choices, selected, window, cx));
        let element = select.clone();
        let events = window.subscribe(&state, cx, move |_, event, _, _| {
            let SelectEvent::Confirm(Some(index)) = event else {
                return;
            };
            element.set_selected_index(*index);
            emit(&element, "change");
        });
        SelectField {
            state,
            _events: events,
        }
    });
    let state = &field.read(cx).state;
    Select::new(state)
        .accessibility_label(title)
        .small()
        .w_full()
        .disabled(disabled(&select))
        .into_any_element()
}

fn button(node: Element, text: String) -> AnyElement {
    let control = node.unchecked_into::<HtmlButtonElement>();
    let title = control
        .get_attribute("aria-label")
        .unwrap_or_else(|| text.clone());
    let glyph = control.get_attribute("data-gpui-icon");
    let tooltip = control.get_attribute("title");
    let variant = control.get_attribute("data-variant");
    let caption = tooltip.clone().filter(|_| {
        super::in_settings()
            && control
                .matches(".connection-row-actions button, .model-release-actions button")
                .unwrap_or(false)
    });
    let widget = kit_button(("form-button", id(&control)))
        .small()
        .h(px(crate::appearance::CONTROL_HEIGHT))
        .self_start()
        .max_w_full();
    let widget = match variant.as_deref() {
        Some("accent") => widget.primary(),
        Some("quiet") => widget.ghost(),
        _ if glyph.is_some() => widget.ghost(),
        _ => widget.outline(),
    };
    // Inline SVGs have whitespace in textContent. They must not overwrite
    // the visible action label taken from the control's title.
    widget
        .when(glyph.is_none() && !text.is_empty(), |b| b.label(text))
        .when_some(glyph, |b, glyph| {
            if let Some(label) = caption {
                b.label(label).text_color(color(ACCENT))
            } else {
                b.size(px(crate::appearance::CONTROL_HEIGHT))
                    .p_0()
                    .child(svg().path(glyph).size(px(16.)).text_color(color(INK)))
            }
        })
        .when_some(tooltip, |b, tooltip| b.tooltip(tooltip))
        .accessibility_label(title)
        .disabled(disabled(&control))
        .on_click(move |_, _, _| {
            activate(&control);
            super::kit::refresh();
        })
        .into_any_element()
}

fn options(node: Element, window: &mut Window, cx: &mut App) -> AnyElement {
    let key = id(&node);
    let rows: Vec<_> = children(&node).collect();
    let selected = rows
        .iter()
        .position(|row| row.get_attribute("aria-selected").as_deref() == Some("true"));
    let state = window.use_keyed_state(("form-list-scroll", key), cx, |_, _| {
        (ScrollHandle::new(), Cell::new(None))
    });
    let (scroll, active) = state.read(cx);
    let scroll = scroll.clone();
    if active.replace(selected) != selected
        && let Some(selected) = selected
    {
        scroll.scroll_to_item(selected);
    }
    let paging = scroll.clone();
    div()
        .when(node.has_attribute(super::PICKER_HAS_MORE), |list| {
            list.on_children_prepainted(move |_, _, _| {
                if paging.max_offset().y + paging.offset().y <= px(40.)
                    && node.has_attribute(super::PICKER_HAS_MORE)
                {
                    let _ = node.remove_attribute(super::PICKER_HAS_MORE);
                    let node = node.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        if node.is_connected() {
                            let _ = node.dispatch_event(&Event::new(super::PICKER_MORE).unwrap());
                        }
                    });
                }
            })
        })
        .id(("form-options", key))
        .w_full()
        .max_h(px(190.))
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .children(rows.into_iter().map(|row| {
            if row.tag_name() != "BUTTON" {
                return div()
                    .px_2()
                    .py_1()
                    .text_sm()
                    .text_color(color(MUTED))
                    .child(row.text_content().unwrap_or_default())
                    .into_any_element();
            }
            let title = row
                .query_selector(".picker-title")
                .ok()
                .flatten()
                .or_else(|| Some(row.clone()))
                .and_then(|text| text.text_content())
                .unwrap_or_default();
            let trailing = row
                .query_selector(".picker-trailing")
                .ok()
                .flatten()
                .and_then(|node| node.get_attribute("data-picker-trailing"))
                .and_then(|data| {
                    serde_json::from_str::<(Tone, Vec<(SharedString, Option<SharedString>)>)>(&data)
                        .ok()
                });
            let selected = row.get_attribute("aria-selected").as_deref() == Some("true");
            let choice = row.clone().unchecked_into::<HtmlButtonElement>();
            div()
                .id(("form-option", id(&row)))
                .role(gpui_kit::Role::ListBoxOption)
                .aria_selected(selected)
                .w_full()
                .px_2()
                .py_1()
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .rounded_sm()
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .hover(|style| style.bg(color(TINT)))
                .when(selected, |d| d.bg(color(TINT)).border_color(color(ACCENT)))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_sm()
                        .text_color(color(INK))
                        .child(title),
                )
                .when_some(trailing, |d, (tone, parts)| {
                    d.child(explained_label(parts, tone, 12.))
                })
                .when(row.has_attribute("aria-current"), |d| {
                    d.child(
                        Icon::new(Glyph::Check)
                            .with_size(px(14.))
                            .text_color(color(ACCENT)),
                    )
                })
                .on_click(move |_, _, _| {
                    choice.click();
                    super::kit::refresh();
                })
                .into_any_element()
        }))
        .into_any_element()
}
