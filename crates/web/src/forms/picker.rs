//! Search and keyboard selection for the controls shown in a chat command.
use super::{append, element, label};
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{
    Element, Event, HtmlButtonElement, HtmlElement, HtmlInputElement, HtmlSelectElement,
    KeyboardEvent, ScrollIntoViewOptions, ScrollLogicalPosition,
};

const OPTIONS: &str = "zentrale-options";

pub(super) fn prepare(controls: &Element) {
    let selects = controls
        .query_selector_all("select:not([data-picker])")
        .unwrap();
    for i in 0..selects.length() {
        if let Some(select) = selects.item(i) {
            attach(&select.unchecked_into(), None);
        }
    }
}

pub(crate) fn refresh(select: &HtmlSelectElement) {
    if select.has_attribute("data-picker") {
        let _ = select.dispatch_event(&Event::new(OPTIONS).unwrap());
    }
}

pub(crate) fn attach(select: &HtmlSelectElement, search: Option<HtmlInputElement>) {
    let field = select.parent_element().unwrap();
    let group = field.parent_element().unwrap();
    let local = search.is_none();
    let placeholder = element("controls").get_attribute("data-command-picker");
    let query: HtmlInputElement = search.unwrap_or_else(|| {
        let input: HtmlInputElement = append(&field, "input", "").unchecked_into();
        input.set_type("search");
        input.set_autocomplete("off");
        input
    });
    if let Some(placeholder) = &placeholder {
        query.set_placeholder(placeholder);
    }
    let list: HtmlElement = append(&group, "div", "").unchecked_into();
    group
        .insert_before(&list, field.next_sibling().as_ref())
        .unwrap();
    list.set_id(&format!("picker-{}", select.name()));
    list.set_class_name("command-options");
    let caption = field
        .first_child()
        .and_then(|node| node.text_content())
        .unwrap_or_default();
    if local {
        query.set_attribute("aria-label", &caption).unwrap();
    }
    for (node, attrs) in [
        (
            query.unchecked_ref::<Element>(),
            [
                ("role", "combobox"),
                ("aria-autocomplete", "list"),
                ("aria-controls", list.id().as_str()),
                ("aria-expanded", "false"),
            ],
        ),
        (
            list.unchecked_ref::<Element>(),
            [
                ("role", "listbox"),
                ("aria-label", caption.as_str()),
                ("aria-live", "off"),
                ("data-picker-options", ""),
            ],
        ),
    ] {
        for (attr, value) in attrs {
            node.set_attribute(attr, value).unwrap();
        }
    }
    select.set_attribute("data-picker", "").unwrap();
    select.set_attribute("aria-hidden", "true").unwrap();
    select.set_hidden(true);
    list.set_hidden(true);
    let picker = Rc::new(Picker {
        select: select.clone(),
        query,
        list,
        local,
        compact: placeholder.is_some(),
    });
    let target = picker.query.clone();
    let state = picker.clone();
    let onfocus = Closure::<dyn Fn()>::new(move || state.expand(true));
    target.set_onfocus(Some(onfocus.into_js_value().unchecked_ref()));
    let state = picker.clone();
    let onblur = Closure::<dyn Fn()>::new(move || state.expand(false));
    target.set_onblur(Some(onblur.into_js_value().unchecked_ref()));

    let state = picker.clone();
    let key = Closure::<dyn Fn(KeyboardEvent)>::new(move |event: KeyboardEvent| {
        if event.is_composing()
            || event.shift_key()
            || event.alt_key()
            || event.ctrl_key()
            || event.meta_key()
            || event.default_prevented()
        {
            return;
        }
        match event.key().as_str() {
            "ArrowUp" => state.step(false),
            "ArrowDown" => state.step(true),
            "Enter" => state.accept(),
            _ => return,
        }
        event.prevent_default();
    });
    target.set_onkeydown(Some(key.into_js_value().unchecked_ref()));
    if local {
        let state = picker.clone();
        let filter = Closure::<dyn Fn()>::new(move || state.rows(true));
        target.set_oninput(Some(filter.into_js_value().unchecked_ref()));
    }
    let state = picker.clone();
    let redraw = Closure::<dyn Fn()>::new(move || state.rows(false));
    let _ =
        select.add_event_listener_with_callback(OPTIONS, redraw.into_js_value().unchecked_ref());

    // Keep the search field focused while a pointer selects an option.
    let down = Closure::<dyn Fn(Event)>::new(|event: Event| {
        if event
            .target()
            .and_then(|node| node.dyn_into::<Element>().ok())
            .and_then(|node| node.closest("button[role=option]").ok().flatten())
            .is_some()
        {
            event.prevent_default();
        }
    });
    picker
        .list
        .set_onmousedown(Some(down.into_js_value().unchecked_ref()));
    let state = picker.clone();
    let click = Closure::<dyn Fn(Event)>::new(move |event: Event| {
        if let Some(index) = event.target().and_then(|node| {
            node.dyn_into::<Element>()
                .ok()?
                .closest("button[role=option]")
                .ok()
                .flatten()?
                .unchecked_into::<HtmlButtonElement>()
                .value()
                .parse::<i32>()
                .ok()
        }) {
            state.select.set_selected_index(index);
            state.accept();
        }
    });
    picker
        .list
        .set_onclick(Some(click.into_js_value().unchecked_ref()));
    picker.rows(false);
    picker.expand(picker.compact);
}

struct Picker {
    select: HtmlSelectElement,
    query: HtmlInputElement,
    list: HtmlElement,
    local: bool,
    compact: bool,
}

impl Picker {
    fn rows(&self, first: bool) {
        let filter = if self.local {
            self.query.value().trim().to_lowercase()
        } else {
            String::new()
        };
        let current = if first {
            -1
        } else {
            self.select.selected_index()
        };
        self.list.set_text_content(None);
        let mut selected = None;
        for i in 0..self.select.length() {
            let Some(option) = self.select.item(i) else {
                continue;
            };
            if option.has_attribute("disabled") || option.has_attribute("hidden") {
                continue;
            }
            let title = option.text_content().unwrap_or_default();
            if !title.to_lowercase().contains(&filter)
                && !option
                    .get_attribute("data-picker-terms")
                    .is_some_and(|terms| terms.to_lowercase().contains(&filter))
            {
                continue;
            }
            let row: HtmlButtonElement = append(&self.list, "button", "").unchecked_into();
            if let Some(trailing) = option.get_attribute("data-picker-trailing")
                && let Ok(((light, dark), parts)) = serde_json::from_str::<(
                    crate::appearance::Tone,
                    Vec<(String, Option<String>)>,
                )>(&trailing)
            {
                row.set_attribute("data-trailing", "").unwrap();
                append(&row, "span", &title).set_class_name("picker-title");
                let detail = append(&row, "span", "");
                detail.set_class_name("picker-trailing");
                detail
                    .set_attribute(
                        "style",
                        &format!("color: light-dark(#{light:06x}, #{dark:06x})"),
                    )
                    .unwrap();
                detail
                    .set_attribute("data-picker-trailing", &trailing)
                    .unwrap();
                super::append_explained_text(
                    &detail,
                    parts
                        .iter()
                        .map(|(text, help)| (text.as_str(), help.as_deref())),
                );
            } else {
                row.set_text_content(Some(&title));
            }
            row.set_type("button");
            row.set_tab_index(-1);
            row.set_value(&i.to_string());
            row.set_id(&format!("{}-{i}", self.list.id()));
            row.set_attribute("role", "option").unwrap();
            row.set_attribute("aria-selected", "false").unwrap();
            if self.compact
                && (option.has_attribute("selected") || option.has_attribute("data-current"))
            {
                row.set_attribute("aria-current", "true").unwrap();
            }
            if current == i as i32 {
                selected = Some(row.unchecked_into());
            }
        }
        if let Some(row) = selected.or_else(|| self.list.first_element_child()) {
            self.highlight(&row);
        } else {
            self.select.set_selected_index(-1);
            let _ = self.query.remove_attribute("aria-activedescendant");
            self.query
                .set_custom_validity(label("Bitte eine Option auswählen."));
            append(&self.list, "p", label("Keine Treffer"));
        }
    }

    fn highlight(&self, row: &Element) {
        if let Ok(Some(active)) = self.list.query_selector("[aria-selected=true]") {
            active.set_attribute("aria-selected", "false").unwrap();
        }
        let active = row.unchecked_ref::<HtmlButtonElement>();
        self.select
            .set_selected_index(active.value().parse().unwrap());
        row.set_attribute("aria-selected", "true").unwrap();
        if !self.list.hidden() {
            self.query
                .set_attribute("aria-activedescendant", &row.id())
                .unwrap();
            if !super::panel().has_attribute("data-native-body") {
                let top = active.offset_top();
                let bottom = top + active.offset_height();
                if top < self.list.scroll_top() {
                    self.list.set_scroll_top(top);
                } else if bottom > self.list.scroll_top() + self.list.client_height() {
                    self.list.set_scroll_top(bottom - self.list.client_height());
                }
            }
        }
        self.query.set_custom_validity("");
    }

    fn expand(&self, open: bool) {
        if self.compact && !open {
            return;
        }
        self.list.set_hidden(!open);
        self.query
            .set_attribute("aria-expanded", if open { "true" } else { "false" })
            .unwrap();
        if self.local && !self.compact {
            self.query.set_value("");
            let title = self
                .select
                .item(self.select.selected_index() as u32)
                .and_then(|option| option.text_content())
                .unwrap_or_default();
            self.query.set_placeholder(if open || title.is_empty() {
                label("Optionen filtern …")
            } else {
                &title
            });
        }
        if open {
            self.rows(false);
        }
        if !open {
            let _ = self.query.remove_attribute("aria-activedescendant");
        }
    }

    fn step(&self, down: bool) {
        let active = self.list.query_selector("[aria-selected=true]").unwrap();
        let next = if down {
            active
                .and_then(|row| row.next_element_sibling())
                .or_else(|| self.list.first_element_child())
        } else {
            active
                .and_then(|row| row.previous_element_sibling())
                .or_else(|| self.list.last_element_child())
        };
        if let Some(row) = next.filter(|row| row.has_attribute("aria-selected")) {
            self.highlight(&row);
            if !super::panel().has_attribute("data-native-body") {
                let scroll = ScrollIntoViewOptions::new();
                scroll.set_block(ScrollLogicalPosition::Nearest);
                row.scroll_into_view_with_scroll_into_view_options(&scroll);
            }
        }
    }

    fn accept(&self) {
        if self.select.selected_index() < 0 {
            return;
        }
        let _ = self.select.dispatch_event(&Event::new("change").unwrap());
        let inputs = element("controls")
            .query_selector_all("input:not([type=hidden]), textarea:not([readonly])")
            .unwrap();
        let mut after = false;
        for i in 0..inputs.length() {
            let Some(input) = inputs.item(i).map(JsCast::unchecked_into::<HtmlElement>) else {
                continue;
            };
            if input.is_same_node(Some(&self.query)) {
                after = true;
            } else if after
                && !input.has_attribute("disabled")
                && input.get_bounding_client_rect().height() > 0.
            {
                let _ = input.focus();
                return;
            }
        }
        element("apply")
            .unchecked_into::<HtmlButtonElement>()
            .click();
    }
}
