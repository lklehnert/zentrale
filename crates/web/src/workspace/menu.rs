//! Native top-layer menu. Outside clicks keep their new focus. Keyboard
//! dismissal and selection return it to the button that opened the menu.
use super::*;
use forms::append;
use web_sys::{Element, HtmlButtonElement, HtmlElement, KeyboardEvent};

pub fn button(parent: &Element, label: &str, click: impl Fn() + 'static) -> HtmlButtonElement {
    let b: HtmlButtonElement = append(parent, "button", label).unchecked_into();
    b.set_type("button");
    let handle = Closure::<dyn Fn()>::new(click);
    b.set_onclick(Some(handle.into_js_value().unchecked_ref()));
    b
}

fn dismiss(menu: &HtmlElement) {
    let _ = menu.hide_popover();
    if let Some(trigger) = menu.next_element_sibling() {
        let _ = trigger.unchecked_ref::<HtmlElement>().focus();
    }
}

pub fn actions(parent: &Element, name: &str, items: &[&str], choose: impl Fn(usize) + 'static) {
    let label = tr("Aktionen für {name}").replace("{name}", name);
    let menu: HtmlElement = append(parent, "div", "").unchecked_into();
    menu.set_class_name("row-menu");
    menu.set_attribute("popover", "auto").unwrap();
    menu.set_attribute("role", "menu").unwrap();
    menu.set_attribute("aria-label", &label).unwrap();
    let trigger: HtmlButtonElement = append(parent, "button", "⋯").unchecked_into();
    trigger.set_type("button");
    trigger.set_attribute("aria-label", &label).unwrap();
    trigger.set_attribute("aria-haspopup", "menu").unwrap();
    trigger.set_popover_target_element(Some(&menu));
    for (i, title) in items.iter().enumerate() {
        let action: HtmlButtonElement = append(&menu, "button", title).unchecked_into();
        action.set_type("button");
        action.set_attribute("role", "menuitem").unwrap();
        action.set_tab_index(-1);
        if i == 0 {
            action.set_attribute("autofocus", "").unwrap()
        }
    }
    let item = |e: &web_sys::Event| e.target()?.dyn_into::<HtmlButtonElement>().ok();
    let click = Closure::<dyn Fn(web_sys::Event)>::new(move |e: web_sys::Event| {
        let Some(b) = item(&e) else { return };
        let menu: HtmlElement = b.parent_element().unwrap().unchecked_into();
        let children = menu.children();
        let Some(i) = (0..children.length()).position(|i| children.item(i).as_ref() == Some(&b))
        else {
            return;
        };
        dismiss(&menu);
        choose(i);
    });
    menu.set_onclick(Some(click.into_js_value().unchecked_ref()));
    let keys = Closure::<dyn Fn(KeyboardEvent)>::new(move |e: KeyboardEvent| {
        let Some(current) = item(&e) else { return };
        let parent: HtmlElement = current.parent_element().unwrap().unchecked_into();
        let next = match e.key().as_str() {
            "ArrowDown" => current
                .next_element_sibling()
                .or_else(|| parent.first_element_child()),
            "ArrowUp" => current
                .previous_element_sibling()
                .or_else(|| parent.last_element_child()),
            "Home" => parent.first_element_child(),
            "End" => parent.last_element_child(),
            "Escape" => {
                e.prevent_default();
                e.stop_propagation();
                dismiss(&parent);
                return;
            }
            "Tab" => {
                let _ = parent.hide_popover();
                return;
            }
            _ => return,
        };
        e.prevent_default();
        if let Some(next) = next {
            let _ = next.unchecked_ref::<HtmlElement>().focus();
        }
    });
    menu.set_onkeydown(Some(keys.into_js_value().unchecked_ref()));
}
