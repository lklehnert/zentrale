//! Only presentation preferences are retained. The in-memory copy also works
//! when the browser disallows access to local storage.
use crate::browser::window;
use crate::forms::append;
use std::cell::Cell;
use wasm_bindgen::prelude::*;
use web_sys::{Element, HtmlElement, HtmlInputElement, HtmlSelectElement, js_sys::Function};

const LOCALE: &str = "zentrale-locale";
const THEME: &str = "zentrale-theme";
const DETAILS: &str = "zentrale-log-diagnostics";

#[derive(Clone, Copy)]
pub struct Display {
    pub english: bool,
    pub dark: bool,
    pub diagnostics: bool,
}

thread_local! {static ACTIVE:Cell<Display>=Cell::new(Display::load());}
pub fn current() -> Display {
    ACTIVE.get()
}
pub fn label(de: &'static str, en: &'static str) -> &'static str {
    if current().english { en } else { de }
}

impl Display {
    fn load() -> Self {
        let storage = window().local_storage().ok().flatten();
        let saved = |key| {
            storage
                .as_ref()
                .and_then(|store| store.get_item(key).ok().flatten())
        };
        let dark = match saved(THEME).as_deref() {
            Some(value) => value == "dark",
            None => window()
                .match_media("(prefers-color-scheme: dark)")
                .ok()
                .flatten()
                .is_some_and(|media| media.matches()),
        };
        Self {
            english: saved(LOCALE).as_deref() == Some("en"),
            dark,
            diagnostics: saved(DETAILS).as_deref() == Some("true"),
        }
    }

    pub fn locale(self) -> &'static str {
        if self.english { "en" } else { "de" }
    }
    pub fn theme(self) -> &'static str {
        if self.dark { "dark" } else { "light" }
    }
    pub fn apply(self) {
        ACTIVE.set(self);
        let doc = window().document().unwrap();
        let root = doc.document_element().unwrap();
        root.set_attribute("lang", self.locale()).unwrap();
        root.set_attribute("data-theme", self.theme()).unwrap();
        root.class_list().remove_2("light", "dark").unwrap();
        root.class_list().add_1(self.theme()).unwrap();
        if let Some(input) = doc.get_element_by_id("draft") {
            let _ = input.set_attribute("aria-label", label("Nachricht", "Message"));
            let _ = input.set_attribute(
                "placeholder",
                label("Nachricht schreiben …", "Write a message …"),
            );
        }
        if let Some(input) = doc.get_element_by_id("side-draft") {
            let _ = input.set_attribute(
                "aria-label",
                label("Frage zum Hauptthread", "Question about the main thread"),
            );
            let _ = input.set_attribute(
                "placeholder",
                label("Nebenfrage stellen …", "Ask a side question …"),
            );
        }
    }

    fn save(self) {
        self.apply();
        if let Ok(Some(store)) = window().local_storage() {
            let _ = store.set_item(LOCALE, self.locale());
            let _ = store.set_item(THEME, self.theme());
            let _ = store.set_item(DETAILS, if self.diagnostics { "true" } else { "false" });
        }
    }
}

fn choice(host: &Element, name: &str, options: [&str; 2], second: bool) -> HtmlSelectElement {
    let row = append(host, "label", "");
    append(&row, "span", "");
    let select: HtmlSelectElement = append(&row, "select", "").unchecked_into();
    select.set_name(name);
    for title in options {
        append(&select, "option", title);
    }
    select.set_selected_index(i32::from(second));
    select
}

pub fn controls(host: &Element, details: bool, changed: impl Fn(Display) + 'static) {
    host.set_text_content(None);
    let group = append(host, "div", "");
    group.set_class_name("display-settings");
    let display = current();
    let locale = choice(&group, "language", ["Deutsch", "English"], display.english);
    let theme = choice(&group, "theme", ["", ""], display.dark);
    let diagnostics = details.then(|| {
        let row = append(&group, "label", "");
        let toggle: HtmlInputElement = append(&row, "input", "").unchecked_into();
        toggle.set_type("checkbox");
        toggle.set_attribute("role", "switch").unwrap();
        toggle.set_checked(display.diagnostics);
        append(&row, "span", "");
        toggle
    });
    let captions = |locale: &HtmlSelectElement,
                    theme: &HtmlSelectElement,
                    diagnostics: &Option<HtmlInputElement>| {
        let caption = |element: &Element, text: &str| {
            element
                .parent_element()
                .unwrap()
                .query_selector("span")
                .unwrap()
                .unwrap()
                .set_text_content(Some(text))
        };
        caption(locale, label("Sprache", "Language"));
        caption(theme, label("Design", "Theme"));
        theme
            .item(0)
            .unwrap()
            .set_text_content(Some(label("Hell", "Light")));
        theme
            .item(1)
            .unwrap()
            .set_text_content(Some(label("Dunkel", "Dark")));
        if let Some(toggle) = diagnostics {
            caption(
                toggle,
                label(
                    "Diagnosedetails im Verlauf",
                    "Show diagnostics in activity logs",
                ),
            )
        }
    };
    captions(&locale, &theme, &diagnostics);
    let update = Closure::<dyn Fn(web_sys::Event)>::new(move |event: web_sys::Event| {
        let group: Element = event.current_target().unwrap().unchecked_into();
        let find = |selector| group.query_selector(selector).unwrap();
        let locale: HtmlSelectElement = find("[name=language]").unwrap().unchecked_into();
        let theme: HtmlSelectElement = find("[name=theme]").unwrap().unchecked_into();
        let diagnostics = find("input").map(JsCast::unchecked_into::<HtmlInputElement>);
        let prefs = Display {
            english: locale.selected_index() == 1,
            dark: theme.selected_index() == 1,
            diagnostics: diagnostics
                .as_ref()
                .map_or_else(|| current().diagnostics, HtmlInputElement::checked),
        };
        prefs.save();
        captions(&locale, &theme, &diagnostics);
        changed(prefs);
    });
    group
        .unchecked_into::<HtmlElement>()
        .set_onchange(Some(update.into_js_value().unchecked_ref()));
}

#[wasm_bindgen]
pub fn display_controls(host: Element, details: bool, changed: Function) {
    controls(&host, details, move |d| {
        let _ = changed.call3(
            &JsValue::NULL,
            &d.locale().into(),
            &d.theme().into(),
            &d.diagnostics.into(),
        );
    });
}
