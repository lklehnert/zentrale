//! Paged account catalog for both browser shells. Only the visible page being
//! changed needs a new subscription. Older rows keep their menu and focus.
use super::*;
use crate::{browser::post, watch};
use forms::append;
use std::cell::{Cell, RefCell};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, HtmlButtonElement, HtmlInputElement, KeyboardEvent, js_sys::Function};

const PAGE: usize = 50;
const REFRESH: &str = "mutation($providerId:String!){refreshModels(providerId:$providerId)}";
const TEST: &str = "mutation($providerId:String!,$modelId:String!){testProvider(providerId:$providerId,modelId:$modelId)}";

pub fn browse(provider: &Value) {
    let host = Form::new(text(provider, "name"), tr("Schließen"), "", json!({})).preview("div");
    Catalog::mount(&host, provider, None);
}

#[wasm_bindgen]
pub struct ModelBrowser(Rc<Catalog>);
#[wasm_bindgen]
impl ModelBrowser {
    #[wasm_bindgen(constructor)]
    pub fn new(
        host: Element,
        send: Function,
        provider: &str,
        edit: Function,
    ) -> Result<Self, JsValue> {
        let provider = serde_json::from_str(provider).map_err(|_| "Invalid provider")?;
        Ok(Self(Catalog::mount(&host, &provider, Some((send, edit)))))
    }
    pub fn update(&self, data: &str, error: &str) {
        self.0
            .render(serde_json::from_str(data).unwrap_or_default(), error)
    }
}

struct Catalog {
    provider: Value,
    embedded: Option<(Function, Function)>,
    input: HtmlInputElement,
    list: Element,
    status: Element,
    outcome: Element,
    more: HtmlButtonElement,
    refresh: HtmlButtonElement,
    offset: Cell<usize>,
    models: RefCell<Vec<Value>>,
    pricing: Function,
    busy: Cell<bool>,
    paged: Cell<bool>,
}

impl Catalog {
    fn mount(host: &Element, provider: &Value, embedded: Option<(Function, Function)>) -> Rc<Self> {
        host.set_text_content(None);
        let root = append(host, "section", "");
        root.set_class_name("model-browser");
        root.set_attribute("aria-label", tr("Sprachmodelle"))
            .unwrap();
        append(&root, "small", trust(text(provider, "kind")).0);
        let bar = append(&root, "div", "");
        let input: HtmlInputElement =
            append(&append(&bar, "label", tr("Modelle suchen")), "input", "").unchecked_into();
        input.set_type("search");
        input.set_placeholder(tr("Name oder Modell-ID"));
        let outcome = append(&root, "output", "");
        let list = append(&root, "div", "");
        let status = append(&root, "div", "");
        status.set_attribute("role", "status").unwrap();
        let view = Rc::new_cyclic(|weak: &std::rc::Weak<Self>| {
            let load = weak.clone();
            let more = menu::button(&root, tr("Mehr anzeigen"), move || {
                if let Some(view) = load.upgrade() {
                    let offset = if view.status.has_attribute("data-error") {
                        view.offset.get()
                    } else {
                        view.models.borrow().len()
                    };
                    view.load(offset)
                }
            });
            let reload = weak.clone();
            let refresh = menu::button(&bar, tr("Aktualisieren"), move || {
                if let Some(view) = reload.upgrade() {
                    view.run(None)
                }
            });
            refresh
                .set_attribute("aria-label", tr("Modelle aktualisieren"))
                .unwrap();
            let search = weak.clone();
            let change = Closure::<dyn Fn()>::new(move || {
                if let Some(view) = search.upgrade() {
                    view.reset()
                }
            });
            input.set_oninput(Some(change.into_js_value().unchecked_ref()));
            let key = Closure::<dyn Fn(KeyboardEvent)>::new(|e: KeyboardEvent| {
                if e.key() == "Enter" {
                    e.prevent_default()
                }
            });
            input.set_onkeydown(Some(key.into_js_value().unchecked_ref()));
            Self {
                provider: provider["id"].clone(),
                embedded,
                input,
                list,
                status,
                outcome,
                more,
                refresh,
                offset: Cell::new(0),
                models: RefCell::default(),
                pricing: report::formatter(r#"{"maximumFractionDigits":6}"#),
                busy: Cell::new(false),
                paged: Cell::new(false),
            }
        });
        view.load(0);
        view
    }

    fn reset(self: &Rc<Self>) {
        self.models.borrow_mut().clear();
        self.list.set_text_content(None);
        self.load(0)
    }

    fn load(self: &Rc<Self>, offset: usize) {
        self.offset.set(offset);
        self.more.set_hidden(true);
        self.status.set_text_content(Some(tr("Suche …")));
        let args = json!({"providerId":self.provider,"projectId":"","search":self.input.value(),"offset":offset,"limit":PAGE+1});
        let view = self.clone();
        watch::live(
            self.embedded.as_ref().map(|(send, _)| send),
            catalog::QUERY,
            args,
            move |data, error| view.render(data, error),
        );
    }

    fn render(self: &Rc<Self>, data: Value, error: &str) {
        if !error.is_empty() || !data["models"].is_array() {
            self.status.set_text_content(Some(if error.is_empty() {
                tr("Keine Daten verfügbar.")
            } else {
                error
            }));
            self.status.set_attribute("data-error", "").unwrap();
            self.more.set_text_content(Some(crate::appearance::variant(
                "Erneut versuchen",
                "Retry",
            )));
            self.more.set_hidden(false);
            return;
        }
        let _ = self.status.remove_attribute("data-error");
        let page = rows(&data, "models");
        let offset = self.offset.get();
        let mut models = self.models.borrow_mut();
        let last = offset + PAGE >= models.len();
        for (i, item) in page.iter().take(PAGE).enumerate() {
            let index = offset + i;
            if models.get(index) == Some(item) {
                continue;
            }
            let card = if let Some(old) = models.get_mut(index) {
                // A reordered snapshot invalidates later pages. Avoid showing
                // a menu for the previous name or the same ID twice.
                if old["id"] != item["id"] || old["name"] != item["name"] {
                    drop(models);
                    self.reset();
                    return;
                }
                *old = item.clone();
                self.list.children().item(index as u32).unwrap()
            } else {
                models.push(item.clone());
                let card = append(&self.list, "article", "");
                card.set_attribute("data-slot", "card").unwrap();
                let top = append(&card, "header", "");
                append(&top, "h3", "");
                let view = Rc::downgrade(self);
                menu::actions(
                    &top,
                    text(item, "name"),
                    &[tr("Modell testen"), tr("Metadaten ergänzen")],
                    move |action| {
                        if let Some(view) = view.upgrade() {
                            view.action(index, action)
                        }
                    },
                );
                append(&card, "code", "");
                append(&card, "dl", "");
                card
            };
            self.detail(&card, item)
        }
        if page.len() <= PAGE {
            models.truncate(offset + page.len());
            while self.list.child_element_count() as usize > models.len() {
                self.list.last_element_child().unwrap().remove()
            }
        }
        self.status.set_text_content(
            models
                .is_empty()
                .then(|| tr("Keine passenden Modelle. Modellliste beim Provider aktualisieren.")),
        );
        self.more.set_text_content(Some(tr("Mehr anzeigen")));
        if last || page.len() <= PAGE {
            self.paged.set(page.len() > PAGE)
        }
        self.more.set_hidden(!self.paged.get());
    }

    fn detail(&self, card: &Element, item: &Value) {
        let get = |tag: &str| card.query_selector(tag).unwrap().unwrap();
        get("h3").set_text_content(Some(text(item, "name")));
        get("code").set_text_content(Some(text(item, "id")));
        let dl = get("dl");
        dl.set_text_content(None);
        let metric = |key: &str, label: &str| {
            let cell = append(&dl, "div", "");
            append(&cell, "dt", label);
            let mut value = report::format(&self.pricing, item[key].as_f64().unwrap_or_default());
            if key == "contextWindow" && item["metadataEstimated"] == true {
                value.push_str(&format!(" · {}", tr("geschätzt")))
            }
            append(&cell, "dd", &value);
        };
        metric("contextWindow", tr("Kontextfenster (Tokens)"));
        if item["pricesKnown"] == true {
            for (key, name) in [
                ("inputPrice", "Input"),
                ("outputPrice", "Output"),
                ("cachedPrice", tr("Cache")),
            ] {
                metric(key, &format!("{name} {}", tr("USD / 1 Mio.")))
            }
        } else {
            let cell = append(&dl, "div", "");
            append(&cell, "dt", tr("Preise"));
            append(&cell, "dd", tr("Preis unbekannt"));
        }
    }

    fn action(self: &Rc<Self>, index: usize, action: usize) {
        let mut model = self.models.borrow()[index].clone();
        if action == 0 {
            return self.run(Some(model["id"].clone()));
        }
        model["providerId"] = self.provider.clone();
        let offset = index / PAGE * PAGE;
        if let Some((_, edit)) = &self.embedded {
            if offset != self.offset.get() {
                self.load(offset)
            }
            let _ = edit.call1(&JsValue::NULL, &model.to_string().into());
        } else {
            watch::close();
            let view = self.clone();
            forms::child(|| metadata(&model), move |_| view.load(offset));
        }
    }

    fn run(self: &Rc<Self>, model: Option<Value>) {
        if self.busy.replace(true) {
            return;
        }
        self.refresh.set_disabled(true);
        self.outcome.set_text_content(Some(tr("Wird geladen …")));
        let (query, args) = match model {
            Some(id) => (TEST, json!({"providerId":self.provider,"modelId":id})),
            None => (REFRESH, json!({"providerId":self.provider})),
        };
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let result = post(query, args).await;
            let Some(view) = weak.upgrade() else { return };
            view.refresh.set_disabled(false);
            view.busy.set(false);
            match result {
                Err(error) => view.outcome.set_text_content(Some(&error)),
                Ok(_) if query == REFRESH => {
                    view.outcome.set_text_content(None);
                    view.reset()
                }
                Ok(data) => view
                    .outcome
                    .set_text_content(Some(if data["testProvider"] == true {
                        tr("Verbindung erfolgreich")
                    } else {
                        tr("Verbindung fehlgeschlagen")
                    })),
            }
        })
    }
}
