//! Paged search shared by the model and repository pickers. A result belongs
//! to one panel, source selection and filter, including retries of later pages.
use super::*;
use crate::{
    browser::{label as tr, post},
    forms::{Submitted, append, element},
};
use std::cell::{Cell, RefCell};
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlButtonElement, HtmlInputElement, HtmlSelectElement, KeyboardEvent};

pub struct Row {
    pub label: String,
    pub value: Value,
    pub selected: bool,
}

pub trait Catalog: Sized + 'static {
    fn query(&self, search: &str, offset: u64) -> (&'static str, Value);
    fn page(&self, data: &Value, offset: u64) -> (Vec<Row>, Option<u64>);

    fn feedback(&self, _: &Value, empty: bool) -> Option<&'static str> {
        empty.then(|| tr("Keine Treffer"))
    }

    fn actions(&self, form: Form) -> Form {
        form
    }

    fn decorate(&self, _: &web_sys::Element, _: &Value) {}

    fn present(
        self,
        form: Form,
        search_label: &str,
        caption: &str,
        done: impl Fn(Value) + 'static,
    ) {
        let form = form.field("search", search_label, "blank", "");
        let search: HtmlInputElement = form.control("search");
        search.set_id("catalog-search");
        let list: HtmlSelectElement =
            append(&append(&form.controls, "label", caption), "select", "").unchecked_into();
        list.set_id("catalog-results");
        list.set_name("selection");
        list.set_size(5);
        list.set_required(true);
        let catalog = Rc::new(Picker {
            source: self,
            items: RefCell::default(),
            request: Cell::new(0),
            offset: Cell::new(0),
        });
        let next = catalog.clone();
        Form::button(&form.controls, tr("Mehr anzeigen"), move || {
            next.fetch(true, false)
        })
        .set_id("catalog-more");
        let state = catalog.clone();
        let refresh = Closure::<dyn Fn()>::new(move || state.fetch(false, true)).into_js_value();
        if let Ok(Some(source)) = form.controls.query_selector("#catalog-source") {
            source
                .unchecked_into::<HtmlSelectElement>()
                .set_onchange(Some(refresh.unchecked_ref()));
        }
        search.set_oninput(Some(refresh.unchecked_ref()));
        if forms::inline() {
            forms::attach_picker(&list, Some(search));
        } else {
            let down = Closure::<dyn Fn(KeyboardEvent)>::new(move |event: KeyboardEvent| {
                if event.key() == "ArrowDown" {
                    event.prevent_default();
                    let _ = list.focus();
                }
            });
            search.set_onkeydown(Some(down.into_js_value().unchecked_ref()));
        }
        let form = catalog.source.actions(form);
        catalog.fetch(false, false);

        form.execute(
            move |_, _| {
                let index = select("catalog-results").selected_index() as usize;
                let selected = catalog.items.borrow().get(index).cloned();
                async move {
                    selected
                        .map(Submitted::Finish)
                        .ok_or_else(|| tr("Bitte wähle einen Eintrag.").into())
                }
            },
            done,
        );
    }
}

struct Picker<C> {
    source: C,
    items: RefCell<Vec<Value>>,
    request: Cell<u64>,
    offset: Cell<u64>,
}
pub fn select(id: &str) -> HtmlSelectElement {
    element(id).unchecked_into()
}

impl<C: Catalog> Picker<C> {
    fn fetch(self: &Rc<Self>, more: bool, debounce: bool) {
        let generation = forms::generation();
        let token = self.request.get() + 1;
        self.request.set(token);
        let search = element("catalog-search")
            .unchecked_into::<HtmlInputElement>()
            .value();
        let list = select("catalog-results");
        let button: HtmlButtonElement = element("catalog-more").unchecked_into();
        button.set_hidden(true);
        forms::clear_feedback();
        if !more {
            self.items.borrow_mut().clear();
            self.offset.set(0);
            list.set_text_content(None);
            forms::refresh_picker(&list);
        }
        let offset = self.offset.get();
        let (query, args) = self.source.query(&search, offset);
        element("feedback").set_text_content(Some(tr("Suche …")));
        let catalog = self.clone();
        let fetch = move || {
            spawn_local(async move {
                if generation != forms::generation() || catalog.request.get() != token {
                    return;
                }
                let reply = post(query, args).await;
                if generation != forms::generation() || catalog.request.get() != token {
                    return;
                }
                forms::clear_feedback();
                let data = match reply {
                    Ok(data) => data,
                    Err(error) => {
                        element("problem").set_text_content(Some(&error));
                        button.set_text_content(Some(crate::appearance::variant(
                            "Erneut versuchen",
                            "Retry",
                        )));
                        button.set_hidden(false);
                        return;
                    }
                };

                let (rows, next) = catalog.source.page(&data, offset);
                let mut items = catalog.items.borrow_mut();
                for row in rows {
                    let index = items.len();
                    let option = append(&list, "option", &row.label);
                    option.set_attribute("value", &index.to_string()).unwrap();
                    if forms::inline() {
                        catalog.source.decorate(&option, &row.value);
                    }
                    if row.selected {
                        option.set_attribute("data-current", "").unwrap();
                    }
                    if index == 0 || (!more && row.selected) {
                        list.set_selected_index(index as i32);
                    }
                    items.push(row.value);
                }
                forms::refresh_picker(&list);
                element("feedback")
                    .set_text_content(catalog.source.feedback(&data, items.is_empty()));
                button.set_text_content(Some(tr("Mehr anzeigen")));
                let next = next.filter(|n| *n > offset);
                button.set_hidden(next.is_none());
                catalog.offset.set(next.unwrap_or_default());
            })
        };
        if debounce {
            let fetch = Closure::once_into_js(fetch);
            let _ = crate::browser::window()
                .set_timeout_with_callback_and_timeout_and_arguments_0(fetch.unchecked_ref(), 200);
        } else {
            fetch();
        }
    }
}
