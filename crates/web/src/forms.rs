//! Form values, validation and submissions for the shared Kit dialog.
use crate::browser::{label, post, window};
pub mod account;
mod kit;
mod native;
mod picker;
pub(crate) use kit::{inline_view, login_view, settings_view};
pub(crate) use picker::{attach as attach_picker, refresh as refresh_picker};
use serde_json::{Value, json};
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, Event, FormData, HtmlButtonElement, HtmlElement, HtmlFormElement};

pub(crate) const PICKER_MORE: &str = "zentrale-picker-more";
pub(crate) const PICKER_HAS_MORE: &str = "data-picker-has-more";

pub(crate) fn append_explained_text<'a>(
    parent: &Element,
    parts: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
) {
    for (text, help) in parts {
        if let Some(help) = help {
            explained_term(parent, text, help);
        } else {
            append(parent, "span", text);
        }
    }
}

fn explained_term(parent: &Element, text: &str, help: &str) {
    let term: HtmlElement = append(parent, "abbr", text).unchecked_into();
    term.set_class_name("explained-term");
    term.set_attribute("aria-description", help).unwrap();

    let tip: HtmlElement = append(&term, "span", help).unchecked_into();
    tip.set_class_name("explained-tooltip");
    tip.set_attribute("popover", "manual").unwrap();
    tip.set_attribute("role", "tooltip").unwrap();
    // The trigger already exposes the description without adding it to the option's name.
    tip.set_attribute("aria-hidden", "true").unwrap();
    let enter = tip.clone();
    let show = Closure::<dyn Fn(Event)>::new(move |event: Event| {
        let Some(anchor) = event
            .current_target()
            .and_then(|el| el.dyn_into::<Element>().ok())
        else {
            return;
        };
        if enter.show_popover().is_err() {
            return;
        }
        let word = anchor.get_bounding_client_rect();
        let popup = enter.get_bounding_client_rect();
        let window = window();
        let viewport_width = window
            .inner_width()
            .ok()
            .and_then(|n| n.as_f64())
            .unwrap_or_default();
        let viewport_height = window
            .inner_height()
            .ok()
            .and_then(|n| n.as_f64())
            .unwrap_or_default();
        let left = (word.x() + (word.width() - popup.width()) / 2.)
            .clamp(8., (viewport_width - popup.width() - 8.).max(8.));
        let below = word.bottom() + 6.;
        let top = if below + popup.height() <= viewport_height - 8. {
            below
        } else {
            (word.top() - popup.height() - 6.).max(8.)
        };
        let _ = enter.style().set_property("left", &format!("{left}px"));
        let _ = enter.style().set_property("top", &format!("{top}px"));
    })
    .into_js_value();
    term.set_onmouseenter(Some(show.unchecked_ref()));
    let hide = Closure::<dyn Fn()>::new(move || {
        let _ = tip.hide_popover();
    })
    .into_js_value();
    term.set_onmouseleave(Some(hide.unchecked_ref()));
    if term.closest("button").ok().flatten().is_none() {
        term.set_tab_index(0);
        term.set_onfocus(Some(show.unchecked_ref()));
        term.set_onblur(Some(hide.unchecked_ref()));
    }
}

pub(crate) fn set_picker_trailing(
    option: &Element,
    parts: &[(&str, Option<&str>)],
    tone: crate::appearance::Tone,
) {
    option
        .set_attribute("data-picker-trailing", &json!([tone, parts]).to_string())
        .unwrap();
}

pub(crate) fn element(id: &str) -> Element {
    panel().query_selector(&format!("#{id}")).unwrap().unwrap()
}

pub(crate) fn panel() -> HtmlElement {
    window()
        .document()
        .unwrap()
        .get_element_by_id("panel")
        .unwrap()
        .unchecked_into()
}

pub(crate) fn is_open() -> bool {
    !panel().hidden()
}

pub(crate) fn set_result(value: &str) {
    let _ = panel().set_attribute("data-result", value);
}

pub(crate) fn cancel() {
    let _ = panel().dispatch_event(&Event::new("cancel").unwrap());
}

fn show() {
    panel().set_hidden(false);
    if inline() || in_settings() {
        let _ = panel().remove_attribute("data-positioned");
        kit::refresh();
    } else {
        kit::show();
    }
}

pub(crate) fn inline() -> bool {
    panel().has_attribute("data-inline")
}

pub(crate) fn loading() -> bool {
    panel().has_attribute("data-loading")
}

pub(crate) fn in_settings() -> bool {
    panel().has_attribute("data-settings")
}

pub(crate) fn settings(run: impl FnOnce()) {
    if !in_settings() && (is_open() || loading()) {
        abandon();
    }
    let panel = panel();
    let _ = panel.set_attribute("data-settings", "");
    set_inline(false);
    run();
}

// Full-page lists (and commands outside settings) reopen after editing.
// Overview dialogs instead refresh their underlying settings page on close.
pub(crate) fn return_to_list() -> bool {
    in_settings() || !crate::browser::location().starts_with("#/settings/")
}

pub(crate) fn detail(run: impl FnOnce()) {
    let _ = panel().remove_attribute("data-settings");
    set_inline(false);
    run();
}

pub(crate) fn command(run: impl FnOnce()) {
    if !inline() && (is_open() || loading()) {
        abandon();
    }
    set_inline(true);
    run();
    if !is_open() && !loading() {
        set_inline(false);
    }
}

pub(crate) fn dismiss_command() {
    if inline() {
        abandon();
    }
}

fn set_inline(inline: bool) {
    let panel = panel();
    let _ = panel.toggle_attribute_with_force("data-inline", inline);
    if inline || in_settings() {
        let _ = panel.set_attribute("role", "region");
        let _ = panel.remove_attribute("aria-modal");
    } else {
        let _ = panel.set_attribute("role", "dialog");
        let _ = panel.set_attribute("aria-modal", "true");
    }
}

fn follow(inline: bool, run: impl FnOnce()) {
    if inline {
        command(run);
    } else {
        run();
    }
}

pub(crate) fn copy(row: &Element, title: &str, text: &str) {
    let value = text.to_owned();
    Form::button(row, title, move || {
        let clipboard = window().navigator().clipboard();
        if clipboard.is_undefined() {
            element("feedback").set_text_content(Some(label("Bitte den Text von Hand kopieren.")));
            return;
        }
        let scope = generation();
        let promise = clipboard.write_text(&value);
        spawn_local(async move {
            let ok = wasm_bindgen_futures::JsFuture::from(promise).await.is_ok();
            if scope == generation()
                && element("feedback")
                    .text_content()
                    .unwrap_or_default()
                    .is_empty()
            {
                element("feedback").set_text_content(Some(if ok {
                    label("Kopiert")
                } else {
                    label("Bitte den Text von Hand kopieren.")
                }));
            }
        })
    });
}

pub fn mount() {
    // All dynamic labels and values go through DOM properties.
    set_result("");
    let _ = panel().remove_attribute("data-saved-id");
    panel().set_inner_html(include_str!("../panel.html"));
    element("dismiss").set_text_content(Some(label("Abbrechen")));
    kit::mount();
}

pub use zentrale_transcript::dom::{append, rows, text};

// An async picker must not reopen after leaving its conversation, including
// a private socket that was closed without a change of URL.
thread_local! { static DISMISSED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; }

pub fn generation() -> u64 {
    DISMISSED.get()
}

pub(crate) fn abandon() {
    let _ = panel().remove_attribute("data-parent");
    let _ = panel().remove_attribute("data-settings");
    close();
}

pub fn close() {
    crate::watch::close();
    DISMISSED.set(DISMISSED.get().wrapping_add(1));
    let _ = panel().remove_attribute("data-loading");
    let (was_open, was_inline) = (is_open(), inline());
    panel().set_hidden(true);
    let _ = panel().remove_attribute("data-modal");
    let _ = panel().remove_attribute("data-destructive");
    set_inline(false);
    let _ = panel().remove_attribute("data-positioned");
    native::reset();
    kit::hide();
    if was_inline {
        kit::return_to_composer();
    }
    panel().set_oncancel(None);
    for id in ["dismiss", "close-panel", "previous"] {
        element(id)
            .unchecked_into::<HtmlButtonElement>()
            .set_onclick(None);
    }
    let _ = element("fields").remove_attribute("aria-busy");
    element("heading").set_text_content(None);
    let controls = element("controls");
    controls
        .unchecked_ref::<web_sys::HtmlElement>()
        .set_oninput(None);
    controls.set_text_content(None);
    clear_feedback();
    element("fields")
        .unchecked_into::<HtmlFormElement>()
        .set_onsubmit(None);
    if was_open {
        let scope = generation();
        spawn_local(async move {
            if scope == generation() && !is_open() {
                let _ = panel().dispatch_event(&Event::new("close").unwrap());
            }
        });
    }
}

// Keep the actual controls, including partial input and selection, while a
// picker or sign-in runs. Only leaf forms without a live watch may be paused.
pub fn child(open: impl FnOnce(), resume: impl Fn(String) + 'static) {
    let host = panel();
    let parent = element("fields");
    let cancel = host.oncancel();
    let outer = host.onclose();
    let nested = host.has_attribute("data-parent");
    let trigger = host.owner_document().and_then(|d| d.active_element());
    let saved = host.get_attribute("data-result").unwrap_or_default();
    let inline = inline();
    parent.remove();
    host.set_attribute("data-parent", "").unwrap();
    mount();
    let restore = Closure::<dyn Fn()>::new(move || {
        if !host.is_connected() || is_open() || host.has_attribute("data-loading") {
            return;
        }
        if !host.has_attribute("data-parent") {
            host.set_onclose(None);
            return;
        }
        let result = host.get_attribute("data-result").unwrap_or_default();
        host.set_onclose(outer.as_ref());
        host.set_oncancel(cancel.as_ref());
        if !nested {
            host.remove_attribute("data-parent").unwrap();
        }
        set_result(if result == "saved" { "saved" } else { &saved });
        host.set_text_content(None);
        host.append_child(&parent).unwrap();
        set_inline(inline);
        show();
        if let Some(trigger) = &trigger {
            kit::focus_on_layout(trigger.clone().unchecked_into());
        }
        resume(result);
    });
    panel().set_onclose(Some(restore.into_js_value().unchecked_ref()));
    open();
}

pub fn reload(_: Value) {
    let _ = window().location().reload();
}

type Prepare = Box<dyn Fn(&mut Value) -> Result<(), String>>;

pub enum Submitted {
    Finish(Value),
    Status(String),
    Update(Box<dyn FnOnce()>),
}

pub fn clear_feedback() {
    element("problem").set_text_content(None);
    element("feedback").set_text_content(None);
}

pub struct Form {
    prepare: Option<Prepare>,
    dismiss: Option<Box<dyn Fn()>>,
    settings_page: bool,
    action: &'static str,
    query: &'static str,
    variables: Value,
    pub(crate) controls: Element,
    fields: Vec<(&'static str, &'static str, Vec<Value>)>,
}

impl Form {
    pub fn new(title: &str, action: &'static str, query: &'static str, variables: Value) -> Self {
        native::reset();
        let apply = element("apply");
        let _ = apply.remove_attribute("role");
        let _ = apply.remove_attribute("aria-checked");
        element("dismiss").set_text_content(Some(label("Abbrechen")));
        element("heading").set_text_content(Some(title));
        element("panel-body").set_scroll_top(0);
        let previous: HtmlButtonElement = element("previous").unchecked_into();
        previous.set_hidden(true);
        previous.set_disabled(false);
        previous.set_onclick(None);
        let _ = element("fields").remove_attribute("aria-busy");
        let controls = element("controls");
        controls.set_text_content(None);
        let _ = controls.set_attribute("data-operation", query);
        let _ = controls.remove_attribute("data-confirm-removal");
        let _ = controls.remove_attribute("data-command-picker");
        let _ = controls.remove_attribute("data-editor");
        let _ = controls.remove_attribute("data-page");
        clear_feedback();
        let _ = controls.remove_attribute("inert");
        controls
            .unchecked_ref::<web_sys::HtmlElement>()
            .set_oninput(None);
        Self {
            prepare: None,
            dismiss: None,
            settings_page: false,
            action,
            query,
            variables,
            controls,
            fields: Vec::new(),
        }
    }

    pub fn prepare(mut self, prepare: impl Fn(&mut Value) -> Result<(), String> + 'static) -> Self {
        self.prepare = Some(Box::new(prepare));
        self
    }

    pub(crate) fn compact_picker(self, placeholder: &str) -> Self {
        if inline() {
            self.controls
                .set_attribute("data-command-picker", placeholder)
                .unwrap();
        }
        self
    }

    pub(crate) fn picker_terms(self, name: &str, terms: impl Fn(&Value) -> &str) -> Self {
        self.picker_options(name, |option, value| {
            let _ = option.set_attribute("data-picker-terms", terms(value));
        })
    }

    pub(crate) fn picker_options(self, name: &str, decorate: impl Fn(&Element, &Value)) -> Self {
        if self.controls.has_attribute("data-command-picker")
            && let Some((_, _, values)) = self.fields.iter().find(|field| field.0 == name)
        {
            let select: web_sys::HtmlSelectElement = self.control(name);
            for (index, value) in values.iter().enumerate() {
                if let Some(option) = select.item(index as u32) {
                    decorate(&option, value);
                }
            }
        }
        self
    }

    pub fn on_dismiss(mut self, action: impl Fn() + 'static) -> Self {
        self.dismiss = Some(Box::new(action));
        self
    }

    pub(crate) fn settings_page(mut self) -> Self {
        self.settings_page = true;
        self
    }

    pub fn link(self, label: &str, url: &str) -> Self {
        if url.starts_with("https://") {
            let link = append(&self.controls, "a", label);
            for (key, value) in [
                ("href", url),
                ("target", "_blank"),
                ("rel", "noopener noreferrer"),
            ] {
                link.set_attribute(key, value).unwrap();
            }
        }
        self
    }

    pub fn secondary(self, label: &str, action: impl Fn() + 'static) -> Self {
        let parent = if in_settings() {
            self.controls
                .last_element_child()
                .filter(|item| item.class_list().contains("actions"))
                .unwrap_or_else(|| {
                    let row = append(&self.controls, "div", "");
                    row.set_class_name("actions");
                    row
                })
        } else {
            self.controls.clone()
        };
        Self::button(&parent, label, move || {
            let inline = inline();
            close();
            follow(inline, &action);
        });
        self
    }

    pub fn button(parent: &Element, label: &str, action: impl Fn() + 'static) -> HtmlButtonElement {
        let button: HtmlButtonElement = append(parent, "button", label).unchecked_into();
        button.set_type("button");
        let click = Closure::<dyn Fn()>::new(move || {
            if !element("controls").has_attribute("inert") {
                action()
            }
        });
        button.set_onclick(Some(click.into_js_value().unchecked_ref()));
        button
    }

    // A check submits the same validated draft as a save. Only a committed
    // change dismisses the editor and refreshes the caller.
    pub fn action(parent: &Element, label: &str, key: &str) -> HtmlButtonElement {
        let button: HtmlButtonElement = append(parent, "button", label).unchecked_into();
        button.set_type("submit");
        button.set_value(key);
        button
    }

    pub fn control<T: JsCast>(&self, name: &str) -> T {
        self.controls
            .query_selector(&format!("[name='{name}']"))
            .unwrap()
            .unwrap()
            .unchecked_into()
    }

    pub fn readonly(self, label: &str, key: &str) -> Self {
        let field = append(&append(&self.controls, "label", label), "textarea", key);
        for (attr, v) in [
            ("readonly", ""),
            ("rows", if key.contains('\n') { "10" } else { "3" }),
            ("spellcheck", "false"),
        ] {
            field.set_attribute(attr, v).unwrap();
        }
        self
    }

    pub fn placeholder(self, name: &str, value: &str) -> Self {
        self.control::<Element>(name)
            .set_attribute("placeholder", value)
            .unwrap();
        self
    }

    pub fn preview(self, tag: &str) -> Element {
        let target = append(&self.controls, tag, "");
        target.set_class_name("preview");
        self.save();
        target
    }

    pub fn error(self, text: &str) -> Self {
        element("problem").set_text_content(Some(text));
        self
    }

    pub fn note(self, text: &str) -> Self {
        if !text.trim().is_empty() {
            append(&self.controls, "p", text);
        }
        self
    }

    pub fn field(
        mut self,
        name: &'static str,
        label: &str,
        kind: &'static str,
        value: &str,
    ) -> Self {
        let label = append(&self.controls, "label", label);
        let input = append(&label, "input", "");
        let typ = match kind.trim_end_matches('?') {
            "current-password" | "new-password" => "password",
            "username" | "blank" | "list" => "text",
            "days" | "tokens" | "cost" => "number",
            other => other,
        };
        for (attr, v) in [
            ("name", name),
            ("type", typ),
            ("value", value),
            ("required", ""),
        ] {
            input.set_attribute(attr, v).unwrap();
        }
        if kind.ends_with('?') || matches!(kind, "search" | "checkbox" | "blank" | "list") {
            input.remove_attribute("required").unwrap();
        }
        if kind == "checkbox" && value == "true" {
            input.set_attribute("checked", "").unwrap();
        }
        if typ == "number" {
            let (min, max, step) = match kind {
                "days" => ("1", Some("3650"), "1"),
                "tokens" => ("0", Some("2147483647"), "1"),
                "cost" => ("0", None, "0.01"),
                _ => ("0", None, "any"),
            };
            input.set_attribute("min", min).unwrap();
            input.set_attribute("step", step).unwrap();
            if let Some(max) = max {
                input.set_attribute("max", max).unwrap();
            }
        }

        let autocomplete = match kind.trim_end_matches('?') {
            "current-password" | "new-password" | "username" | "email" => {
                kind.trim_end_matches('?')
            }
            _ => "off",
        };
        input.set_attribute("autocomplete", autocomplete).unwrap();
        self.fields.push((name, kind, Vec::new()));
        self
    }

    pub fn check(self, name: &'static str, label: &str, value: bool) -> Self {
        self.field(
            name,
            label,
            "checkbox",
            if value { "true" } else { "false" },
        )
    }

    pub fn checks(
        mut self,
        name: &'static str,
        options: impl IntoIterator<Item = (String, Value)>,
        current: &[Value],
    ) -> Self {
        let mut values = Vec::new();
        for (label, value) in options {
            let item = append(&append(&self.controls, "label", &label), "input", "");
            item.set_attribute("type", "checkbox").unwrap();
            item.set_attribute("name", name).unwrap();
            item.set_attribute("value", &values.len().to_string())
                .unwrap();
            if current.contains(&value) {
                item.set_attribute("checked", "").unwrap();
            }
            values.push(value);
        }
        self.fields.push((name, "checks", values));
        self
    }

    /// Short single-choice lists use the same stable option indices as a select.
    pub fn radio_choices(
        mut self,
        name: &'static str,
        label: &str,
        options: Vec<(String, String, Value)>,
        current: &Value,
    ) -> Self {
        let group = append(&self.controls, "fieldset", "");
        group.set_class_name("panel-choices");
        append(&group, "legend", label);
        let selected = options
            .iter()
            .position(|(_, _, v)| v == current)
            .unwrap_or(0);
        let mut values = Vec::with_capacity(options.len());
        for (title, detail, value) in options {
            let item = append(&group, "label", "");
            let input: web_sys::HtmlInputElement = append(&item, "input", "").unchecked_into();
            input.set_type("radio");
            input.set_name(name);
            input.set_value(&values.len().to_string());
            input.set_checked(values.len() == selected);
            let text = append(&item, "span", &title);
            if !detail.is_empty() {
                append(&text, "small", &detail);
            }
            values.push(value);
        }
        self.fields.push((name, "select", values));
        self
    }

    pub fn select(
        mut self,
        name: &'static str,
        label: &str,
        options: impl IntoIterator<Item = (String, Value)>,
        current: &Value,
    ) -> Self {
        let control = append(&append(&self.controls, "label", label), "select", "");
        control.set_attribute("name", name).unwrap();
        control.set_attribute("required", "").unwrap();
        let mut values = Vec::new();
        for (text, value) in options {
            let item = append(&control, "option", &text);
            item.set_attribute("value", &values.len().to_string())
                .unwrap();
            if !current.is_null() && value == *current {
                item.set_attribute("selected", "").unwrap()
            }
            values.push(value);
        }
        self.fields.push((name, "select", values));
        self
    }

    // Keep the original option IDs while filtering. Indexing the filtered
    // list could otherwise submit a different account with a similar name.
    pub fn searchable(self, name: &str, caption: &str) -> Self {
        use web_sys::{HtmlInputElement, HtmlSelectElement, KeyboardEvent};
        if inline() {
            return self;
        }
        let select: HtmlSelectElement = self.control(name);
        let control = select.parent_node().unwrap();
        let row = append(&self.controls, "label", caption);
        self.controls.insert_before(&row, Some(&control)).unwrap();
        let search: HtmlInputElement = append(&row, "input", "").unchecked_into();
        search.set_autocomplete("off");
        select.set_size(5);
        let items: Vec<_> = (0..select.length())
            .filter_map(|i| select.item(i))
            .map(|item| (item.text_content().unwrap_or_default().to_lowercase(), item))
            .collect();
        let list = select.clone();
        let filter = Closure::<dyn Fn(web_sys::Event)>::new(move |event: web_sys::Event| {
            let query = event
                .target()
                .unwrap()
                .unchecked_into::<HtmlInputElement>()
                .value()
                .to_lowercase();
            let current = list.value();
            list.set_text_content(None);
            for (name, item) in &items {
                if name.contains(query.trim()) {
                    list.append_child(item).unwrap();
                }
            }
            list.set_value(&current);
            if list.selected_index() < 0 {
                list.set_selected_index(0);
            }
        });
        search.set_oninput(Some(filter.into_js_value().unchecked_ref()));
        let arrow = Closure::<dyn Fn(KeyboardEvent)>::new(move |event: KeyboardEvent| {
            if event.key() == "ArrowDown" {
                event.prevent_default();
                let _ = select.focus();
            }
        });
        search.set_onkeydown(Some(arrow.into_js_value().unchecked_ref()));
        self
    }

    pub fn list(self, name: &'static str, label: &str, values: &Value) -> Self {
        let value = values
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        self.field(name, label, "list", &value)
    }

    pub fn multiline(mut self, name: &'static str, label: &str, value: &str) -> Self {
        let control = append(&append(&self.controls, "label", label), "textarea", value);
        control.set_attribute("name", name).unwrap();
        control.set_attribute("rows", "7").unwrap();
        self.fields.push((name, "textarea", Vec::new()));
        self
    }

    fn values(&self) -> Result<Value, String> {
        let data = FormData::new_with_form(&element("fields").unchecked_into()).unwrap();
        let mut args = self.variables.clone();
        for &(name, kind, ref options) in &self.fields {
            let raw = data.get(name).as_string().unwrap_or_default();
            if kind.ends_with('?') && raw.is_empty() {
                continue;
            }
            let value = match kind {
                "checks" => Value::Array(
                    data.get_all(name)
                        .iter()
                        .map(|v| {
                            v.as_string()
                                .and_then(|s| s.parse::<usize>().ok())
                                .and_then(|i| options.get(i))
                                .cloned()
                                .ok_or("Ungültige Auswahl.")
                        })
                        .collect::<Result<_, _>>()?,
                ),
                "select" => raw
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| options.get(i))
                    .ok_or("Bitte eine Option auswählen.")?
                    .clone(),
                "list" => Value::Array(
                    raw.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| json!(s))
                        .collect(),
                ),
                "checkbox" => Value::Bool(data.has(name)),
                "number" | "number?" | "days" | "tokens" | "cost" => {
                    Value::Number(raw.parse().map_err(|_| "Ungültige Zahl")?)
                }
                _ => Value::String(raw),
            };
            if let Some((parent, field)) = name.split_once('.') {
                args[parent][field] = value;
            } else {
                args[name] = value;
            }
        }
        if let Some(prepare) = &self.prepare {
            prepare(&mut args)?;
        }
        Ok(args)
    }

    pub fn choose(
        self,
        label: &str,
        options: impl IntoIterator<Item = (String, Value)>,
        done: impl Fn(Value) + 'static,
    ) {
        self.select("selection", label, options, &Value::Null)
            .show(move |mut data| done(data["selection"].take()))
    }

    pub fn toggle(self, enabled: bool, done: impl Fn(Value) + 'static) {
        let apply = element("apply");
        apply.set_attribute("role", "switch").unwrap();
        apply
            .set_attribute("aria-checked", if enabled { "true" } else { "false" })
            .unwrap();
        self.show(done);
        element("dismiss")
            .unchecked_into::<HtmlElement>()
            .set_hidden(true);
    }

    pub fn save(self) {
        self.show(|_| {});
    }

    pub fn show(self, done: impl Fn(Value) + 'static) {
        let query = self.query;
        self.execute(
            move |args, _| async move {
                if query.is_empty() {
                    Ok(Submitted::Finish(args))
                } else {
                    post(query, args).await.map(Submitted::Finish)
                }
            },
            done,
        )
    }

    pub fn execute<F: Future<Output = Result<Submitted, String>> + 'static>(
        mut self,
        submit_request: impl Fn(Value, String) -> F + 'static,
        done: impl Fn(Value) + 'static,
    ) {
        if inline() {
            picker::prepare(&element("controls"));
        }
        let login = window()
            .document()
            .unwrap()
            .body()
            .unwrap()
            .class_list()
            .contains("login");
        let _ = panel()
            .toggle_attribute_with_force("data-modal", !login && !inline() && !in_settings());
        let _ = panel().toggle_attribute_with_force(
            "data-destructive",
            matches!(
                self.query,
                "deleteConversation"
                    | "deleteResource"
                    | "deleteDomainShare"
                    | "clearWorkspace"
                    | "disconnectGitConnection"
            ) || matches!(self.variables["action"].as_str(), Some("delete" | "remove"))
                || self.variables["remove"] == true
                || self.variables["disconnect"] == true
                || self.controls.has_attribute("data-confirm-removal"),
        );
        let dismiss: HtmlButtonElement = element("dismiss").unchecked_into();
        let view =
            self.query.is_empty() && self.action == label("Schließen") && self.dismiss.is_none();
        let nested = panel().has_attribute("data-parent");
        let settings_page = self.settings_page && in_settings() && !nested;
        dismiss.set_hidden(login || view || settings_page);
        let close_button: HtmlButtonElement = element("close-panel").unchecked_into();
        close_button.set_hidden(login || settings_page);
        close_button.set_disabled(false);
        let caption = label(if nested || in_settings() {
            "Zurück"
        } else {
            "Schließen"
        });
        close_button.set_title(caption);
        let _ = close_button.set_attribute("aria-label", caption);
        close_button
            .first_element_child()
            .unwrap()
            .set_text_content(Some(if nested { "←" } else { "×" }));
        let on_dismiss = self.dismiss.take();
        let cancel = Closure::<dyn Fn(Event)>::new(move |e: Event| {
            e.prevent_default();
            if !login
                && !settings_page
                && !element("dismiss")
                    .unchecked_into::<HtmlButtonElement>()
                    .disabled()
            {
                close();
                if let Some(action) = &on_dismiss {
                    action();
                }
            }
        })
        .into_js_value();
        dismiss.set_onclick(Some(cancel.unchecked_ref()));
        close_button.set_onclick(Some(cancel.unchecked_ref()));
        panel().set_oncancel(Some(cancel.unchecked_ref()));
        let mutation = !self.query.is_empty();
        let button: HtmlButtonElement = element("apply").unchecked_into();
        button.set_disabled(false);
        button.set_hidden(view || element("controls").has_attribute("data-command-picker"));
        dismiss.set_disabled(false);
        button.set_text_content(Some(self.action));
        let buttons = [
            button.clone(),
            dismiss,
            close_button,
            element("previous").unchecked_into::<HtmlButtonElement>(),
        ];
        let done = Rc::new(done);
        let submit = Closure::<dyn Fn(Event)>::new(move |e: Event| {
            e.prevent_default();
            if button.disabled() {
                return;
            }
            clear_feedback();
            let action = e
                .dyn_ref::<web_sys::SubmitEvent>()
                .and_then(|event| event.submitter())
                .and_then(|item| item.get_attribute("value"))
                .unwrap_or_default();
            let args = match self.values() {
                Ok(args) => args,
                Err(error) => {
                    element("problem").set_text_content(Some(&error));
                    return;
                }
            };
            let focus = panel()
                .owner_document()
                .and_then(|document| document.active_element())
                .filter(|node| panel().contains(Some(node)))
                .map(JsCast::unchecked_into::<HtmlElement>);
            let _ = self.controls.set_attribute("inert", "");
            let _ = element("fields").set_attribute("aria-busy", "true");
            for button in &buttons {
                button.set_disabled(true);
            }
            let scope = DISMISSED.get();
            let request = submit_request(args, action);
            let (buttons, done) = (buttons.clone(), done.clone());
            spawn_local(async move {
                let reply = request.await;
                if scope != DISMISSED.get() {
                    return;
                }
                let _ = element("controls").remove_attribute("inert");
                let _ = element("fields").remove_attribute("aria-busy");
                for button in buttons {
                    button.set_disabled(false);
                }
                if matches!(&reply, Ok(Submitted::Update(_) | Submitted::Status(_)))
                    && let Some(focus) = focus.filter(|node| node.is_connected())
                {
                    let _ = focus.focus();
                }
                match reply {
                    Ok(Submitted::Update(update)) => update(),
                    Ok(Submitted::Status(message)) => {
                        element("feedback").set_text_content(Some(&message))
                    }
                    Ok(Submitted::Finish(data)) => {
                        if mutation {
                            set_result("saved");
                        }
                        let inline = inline();
                        close();
                        follow(inline, || done(data));
                    }
                    Err(error) => {
                        element("problem").set_text_content(Some(&error));
                        let focus = element("controls")
                            .query_selector("[aria-invalid=true]")
                            .unwrap()
                            .unwrap_or_else(|| element("problem"));
                        let _ = focus.unchecked_into::<web_sys::HtmlElement>().focus();
                    }
                }
            });
        });
        element("fields")
            .unchecked_into::<HtmlFormElement>()
            .set_onsubmit(Some(submit.into_js_value().unchecked_ref()));
        show();
    }
}

pub async fn account(prefetched: Option<String>) -> Option<Value> {
    let result = match prefetched.and_then(|body| serde_json::from_str::<Value>(&body).ok()) {
        Some(data) if data["status"]["authenticated"].is_boolean() => Ok(data),
        _ => post("status", json!({})).await,
    };
    if let Ok(data) = &result
        && data["status"]["authenticated"] == true
    {
        return Some(data["status"]["user"].clone());
    }
    window()
        .document()
        .unwrap()
        .body()
        .unwrap()
        .set_class_name("login");
    let status = match result {
        Err(err) => {
            Form::new(
                label("Verbindung unterbrochen"),
                label("Erneut versuchen"),
                "",
                json!({}),
            )
            .note(&err)
            .show(reload);
            return None;
        }
        Ok(data) => data["status"].clone(),
    };
    if status["oidc"] == true {
        let _ = window().location().replace("/auth/oidc/start");
        return None;
    }
    let setup = status["needsSetup"] == true;
    account::authenticate(setup, reload);
    None
}

pub fn load(query: &'static str, args: Value, open: impl FnOnce(Value) + 'static) {
    load_result(query, args, move |result| match result {
        Ok(data) => open(data),
        Err(error) => Form::new(
            label("Anfrage fehlgeschlagen"),
            label("Schließen"),
            "",
            json!({}),
        )
        .note(&error)
        .save(),
    })
}

pub fn load_result(
    query: &'static str,
    args: Value,
    open: impl FnOnce(Result<Value, String>) + 'static,
) {
    let location = crate::browser::location();
    let scope = DISMISSED.get();
    let _ = panel().set_attribute("data-loading", "");
    if in_settings() {
        kit::refresh();
    }
    spawn_local(async move {
        let result = post(query, args).await;
        if scope != DISMISSED.get() || location != crate::browser::location() || is_open() {
            return;
        }
        let _ = panel().remove_attribute("data-loading");
        follow(inline(), || open(result));
    })
}

#[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
export function nextRows(button){
  const observer=new IntersectionObserver(entries=>{
    if(!button.isConnected||entries.some(e=>e.isIntersecting)){
      observer.disconnect();
      if(button.isConnected)button.click();
    }
  },{rootMargin:'100px'});
  button.addEventListener('click',()=>observer.disconnect(),{once:true});
  observer.observe(button);
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name=nextRows)]
    fn observe(button: &HtmlButtonElement);
}

pub(crate) fn more_rows(body: &Element, next_page: impl FnOnce(&Element) + 'static) {
    let body = body.clone();
    let button: HtmlButtonElement = append(
        &body.parent_element().unwrap().parent_element().unwrap(),
        "button",
        label("Weitere Zeilen"),
    )
    .unchecked_into();
    button.set_type("button");
    let next = Closure::once(move |e: Event| {
        e.current_target()
            .unwrap()
            .unchecked_into::<Element>()
            .remove();
        next_page(&body)
    });
    button.set_onclick(Some(next.into_js_value().unchecked_ref()));
    observe(&button);
}
