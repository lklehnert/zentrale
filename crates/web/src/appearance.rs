//! Only presentation preferences are retained. The in-memory copy also works
//! when the browser disallows access to local storage.
use crate::browser::window;
use crate::forms::append;
use gpui_kit::{ElementId, Styled as _, component::button::Button};
use std::cell::Cell;
use wasm_bindgen::prelude::*;
use web_sys::{Element, HtmlElement, HtmlSelectElement};

const LOCALE: &str = "zentrale-locale";
const THEME: &str = "zentrale-theme";
const DETAILS: &str = "zentrale-log-diagnostics";

pub(crate) type Tone = (u32, u32);
pub(crate) const BACKGROUND: Tone = (0xffffff, 0x17181d);
pub(crate) const INK: Tone = (0x212232, 0xf2f2f7);
pub(crate) const MUTED: Tone = (0x686b7d, 0xadafc2);
pub(crate) const LINE: Tone = (0xe6e6ee, 0x32333e);
pub(crate) const ACCENT: Tone = (0x5949cf, 0xb7adff);
pub(crate) const HOVER: Tone = (0x4637b5, 0xd4ccff);
pub(crate) const TINT: Tone = (0xece9fc, 0x35314e);
pub(crate) const SURFACE: Tone = (0xffffff, 0x23242c);
pub(crate) const NAVIGATION: Tone = (0xf7f7fa, 0x121318);
pub(crate) const CODE: Tone = (0xf4f4f8, 0x292a34);
pub(crate) const CONTROL_HEIGHT: f32 = 32.;
pub(crate) const CONTROL_RADIUS: f32 = 6.;
pub(crate) const FONT_FAMILY: &str = "Noto Sans";

pub(crate) fn kit_button(id: impl Into<ElementId>) -> Button {
    Button::new(id).cursor_pointer()
}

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
pub fn label(de: &'static str) -> &'static str {
    if current().english {
        crate::translation::english(de)
    } else {
        de
    }
}

pub fn variant(de: &'static str, en: &'static str) -> &'static str {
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
    pub fn color(self, tone: Tone) -> u32 {
        if self.dark { tone.1 } else { tone.0 }
    }

    pub fn apply(self) {
        ACTIVE.set(self);
        let doc = window().document().unwrap();
        let root = doc.document_element().unwrap();
        root.set_attribute("lang", self.locale()).unwrap();
        root.set_attribute("data-theme", self.theme()).unwrap();
        root.class_list().remove_2("light", "dark").unwrap();
        root.class_list().add_1(self.theme()).unwrap();
        let style = root.unchecked_ref::<HtmlElement>().style();
        let _ = style.set_property("--control-height", &format!("{CONTROL_HEIGHT}px"));
        let _ = style.set_property("--control-radius", &format!("{CONTROL_RADIUS}px"));
        for (name, tone) in [
            ("--foreground", INK),
            ("--background", BACKGROUND),
            ("--surface", SURFACE),
            ("--border", LINE),
            ("--muted", MUTED),
            ("--primary", ACCENT),
            ("--primary-foreground", SURFACE),
            ("--field", (BACKGROUND.0, CODE.1)),
        ] {
            let _ = style.set_property(name, &format!("#{:06x}", self.color(tone)));
        }
        if let Some(input) = doc.get_element_by_id("draft") {
            let _ = input.set_attribute("aria-label", label("Nachricht"));
            let _ = input.set_attribute("placeholder", label("Nachricht schreiben …"));
        }
        if let Some(input) = doc.get_element_by_id("side-draft") {
            let _ = input.set_attribute("aria-label", label("Frage zum Hauptthread"));
            let _ = input.set_attribute("placeholder", label("Nebenfrage stellen …"));
        }
    }

    pub(crate) fn save(self) {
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

pub fn controls(host: &Element, changed: impl Fn(Display) + 'static) {
    host.set_text_content(None);
    let group = append(host, "div", "");
    group.set_class_name("display-settings");
    let display = current();
    let locale = choice(&group, "language", ["Deutsch", "English"], display.english);
    let theme = choice(&group, "theme", ["", ""], display.dark);
    let captions = |locale: &HtmlSelectElement, theme: &HtmlSelectElement| {
        let caption = |element: &Element, text: &str| {
            element
                .parent_element()
                .unwrap()
                .query_selector("span")
                .unwrap()
                .unwrap()
                .set_text_content(Some(text))
        };
        caption(locale, label("Sprache"));
        caption(theme, label("Design"));
        theme.item(0).unwrap().set_text_content(Some(label("Hell")));
        theme
            .item(1)
            .unwrap()
            .set_text_content(Some(label("Dunkel")));
    };
    captions(&locale, &theme);
    let update = Closure::<dyn Fn(web_sys::Event)>::new(move |event: web_sys::Event| {
        let group: Element = event.current_target().unwrap().unchecked_into();
        let find = |selector| group.query_selector(selector).unwrap();
        let locale: HtmlSelectElement = find("[name=language]").unwrap().unchecked_into();
        let theme: HtmlSelectElement = find("[name=theme]").unwrap().unchecked_into();
        let prefs = Display {
            english: locale.selected_index() == 1,
            dark: theme.selected_index() == 1,
            ..current()
        };
        prefs.save();
        captions(&locale, &theme);
        changed(prefs);
    });
    group
        .unchecked_into::<HtmlElement>()
        .set_onchange(Some(update.into_js_value().unchecked_ref()));
}
