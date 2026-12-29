//! Keep fields mounted when going back, so unsaved edits and selections survive.
//! Disable future steps until reached. The browser validates the current step.
use super::*;
use web_sys::HtmlElement;

fn step(index: usize, submit: &str) {
    clear_feedback();
    let controls = element("controls");
    let pages = controls.query_selector_all("fieldset[data-page]").unwrap();
    let count = pages.length() as usize;
    for i in 0..count {
        let page: HtmlElement = pages.item(i as u32).unwrap().unchecked_into();
        page.set_hidden(index != i);
        if i > index {
            page.set_attribute("disabled", "").unwrap()
        } else {
            page.remove_attribute("disabled").unwrap()
        }
    }
    element("previous")
        .unchecked_into::<HtmlButtonElement>()
        .set_hidden(index == 0);
    element("apply").set_text_content(Some(if index + 1 < count {
        label("Weiter")
    } else {
        submit
    }));
    controls
        .set_attribute("data-page", &index.to_string())
        .unwrap();
    element("panel-body").set_scroll_top(0);
    if let Some(first) = controls
        .query_selector("fieldset:not([hidden]) :is(input,select,textarea)")
        .unwrap()
        && !native::focus(&first)
    {
        let _ = first.unchecked_into::<HtmlElement>().focus();
    }
}

pub fn focus(name: &str) {
    let controls = element("controls");
    let Ok(Some(input)) = controls.query_selector(&format!("[name='{name}']")) else {
        return;
    };
    if let Ok(Some(details)) = input.closest("details") {
        let _ = details.set_attribute("open", "");
    }
    if let Ok(Some(page)) = input.closest("fieldset[data-page][hidden]") {
        let pages = controls.query_selector_all("fieldset[data-page]").unwrap();
        if let Some(index) = (0..pages.length()).find(|i| {
            pages
                .item(*i)
                .is_some_and(|node| node.is_same_node(Some(&page)))
        }) {
            step(
                index as usize,
                &element("apply").text_content().unwrap_or_default(),
            );
        }
    }
    if !native::focus(&input) {
        let _ = input.unchecked_into::<HtmlElement>().focus();
    }
}

fn current() -> Option<usize> {
    element("controls").get_attribute("data-page")?.parse().ok()
}

pub(super) fn advance(submit: &str) -> bool {
    if let Some(i) = current()
        && element("controls")
            .query_selector("fieldset[data-page][disabled]")
            .unwrap()
            .is_some()
    {
        step(i + 1, submit);
        return true;
    }
    false
}

impl Form {
    pub fn page(mut self, title: &str) -> Self {
        self.controls = append(&element("controls"), "fieldset", "");
        self.controls.set_attribute("data-page", "").unwrap();
        append(&self.controls, "legend", title);
        self
    }
    pub fn guided(mut self) {
        self.controls = element("controls");
        let caption = self.action;
        let previous: HtmlButtonElement = element("previous").unchecked_into();
        previous.set_text_content(Some(label("Zurück")));
        let back = Closure::<dyn Fn()>::new(move || {
            if let Some(i) = current() {
                step(i.saturating_sub(1), caption)
            }
        });
        previous.set_onclick(Some(back.into_js_value().unchecked_ref()));
        self.save();
        step(0, caption)
    }
}
