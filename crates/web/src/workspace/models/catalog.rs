//! Search the account catalog for new and existing conversations, model
//! defaults and services. A result belongs to one open panel and one filter.
use super::*;
use crate::{
    browser::post,
    forms::{Submitted, append, element},
};
use std::cell::{Cell, RefCell};
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlButtonElement, HtmlInputElement, HtmlSelectElement, KeyboardEvent};

const QUERY: &str = "query($providerId:String!,$projectId:String!,$search:String!,$offset:Int!){
        models(providerId:$providerId,projectId:$projectId,search:$search,offset:$offset,limit:100){
        id name contextWindow reasoningLevels}}";

struct Catalog {
    project: String,
    sources: Vec<Value>,
    current: Value,
    models: RefCell<Vec<Value>>,
    request: Cell<u64>,
}

fn select(id: &str) -> HtmlSelectElement {
    element(id).unchecked_into()
}

impl Catalog {
    fn source(&self) -> &Value {
        let index = if self.sources.len() == 1 {
            0
        } else {
            select("catalog-source").selected_index() as usize
        };
        &self.sources[index]
    }

    fn fetch(self: &Rc<Self>, more: bool) {
        let generation = forms::generation();
        let token = self.request.get() + 1;
        self.request.set(token);
        let source = self.source();
        let search = element("catalog-search")
            .unchecked_into::<HtmlInputElement>()
            .value();
        let list = select("catalog-results");
        let button: HtmlButtonElement = element("catalog-more").unchecked_into();
        button.set_hidden(true);
        forms::clear_feedback();
        if !more {
            self.models.borrow_mut().clear();
            list.set_text_content(None);
        }
        let offset = self.models.borrow().len();
        let args = json!({"providerId":source["id"],"search":search,"projectId":self.project,"offset":offset});
        element("feedback").set_text_content(Some(tr("Suche …", "Searching …")));
        let catalog = self.clone();
        spawn_local(async move {
            let reply = post(QUERY, args).await;
            if generation != forms::generation() || catalog.request.get() != token {
                return;
            }
            forms::clear_feedback();
            let data = match reply {
                Ok(data) => data,
                Err(error) => {
                    element("problem").set_text_content(Some(&error));
                    button.set_text_content(Some(tr("Erneut versuchen", "Retry")));
                    button.set_hidden(false);
                    return;
                }
            };
            let rows = rows(&data, "models");
            let mut items = catalog.models.borrow_mut();
            for entry in rows {
                let mut label = text(entry, "name").to_owned();
                let id = text(entry, "id");
                if label.is_empty() {
                    label = id.to_owned()
                } else if label != id {
                    label.push_str(&format!(" · {id}"))
                }
                if let Some(window) = entry["contextWindow"].as_u64().filter(|n| *n > 0) {
                    label.push_str(&format!(" · {window} Tokens"));
                }
                append(&list, "option", &label)
                    .set_attribute("value", &items.len().to_string())
                    .unwrap();
                items.push(entry.clone());
            }
            if items.is_empty() {
                element("feedback")
                    .set_text_content(Some(tr("Keine passenden Modelle", "No matching models")));
            }
            button.set_text_content(Some(tr("Mehr anzeigen", "Show more")));
            button.set_hidden(rows.len() < 100);
            if !more && !items.is_empty() {
                let current = &catalog.current;
                let selected = items.iter().position(|m| {
                    m["id"] == current["modelId"] && catalog.source()["id"] == current["providerId"]
                });
                list.set_selected_index(selected.unwrap_or_default() as i32);
            }
        });
    }

    fn choice(&self) -> Result<Value, String> {
        let index = select("catalog-results").selected_index() as usize;
        let mut model = self
            .models
            .borrow()
            .get(index)
            .cloned()
            .ok_or(tr("Wähle ein Modell.", "Select a model."))?;
        let source = self.source();
        model["providerId"] = source["id"].clone();
        model["providerKind"] = source["kind"].clone();
        model["providerName"] = source["name"].clone();
        model["modelId"] = model["id"].clone();
        Ok(model)
    }
}

pub(super) fn open(sources: Vec<Value>, project: &str, target: Value) {
    let draft = target["title"].is_string();
    let title = target["title"]
        .as_str()
        .unwrap_or_else(|| tr("Modellkatalog", "Model catalog"));
    let Some(first) = sources.first() else {
        return actions::inspect(
            title,
            tr("Kein Provider verfügbar.", "No providers available."),
        );
    };
    let mut form = Form::new(title, tr("Weiter", "Next"), "", json!({}));
    if sources.len() == 1 {
        form = form.note(&format!(
            "{} · {}",
            text(first, "name"),
            trust(text(first, "kind")).0
        ));
    } else {
        let options = sources.iter().map(|p| {
            (
                format!("{} · {}", text(p, "name"), trust(text(p, "kind")).0),
                p["id"].clone(),
            )
        });
        form = form.select(
            "providerId",
            "Provider",
            options,
            &target["current"]["providerId"],
        );
        form.control::<web_sys::Element>("providerId")
            .set_id("catalog-source");
    }
    form = form.field("search", tr("Modelle suchen", "Search models"), "blank", "");
    let search: HtmlInputElement = form.control("search");
    search.set_id("catalog-search");
    let list: HtmlSelectElement = append(
        &append(
            &form.controls,
            "label",
            tr("Sprachmodelle", "Language models"),
        ),
        "select",
        "",
    )
    .unchecked_into();
    list.set_id("catalog-results");
    list.set_name("selection");
    list.set_size(5);
    list.set_required(true);
    let catalog = Rc::new(Catalog {
        sources,
        project: project.into(),
        current: target["current"].clone(),
        models: RefCell::default(),
        request: Cell::new(0),
    });
    let next = catalog.clone();
    Form::button(
        &form.controls,
        tr("Mehr anzeigen", "Show more"),
        move || next.fetch(true),
    )
    .set_id("catalog-more");
    let state = catalog.clone();
    let refresh = Closure::<dyn Fn()>::new(move || state.fetch(false)).into_js_value();
    if catalog.sources.len() > 1 {
        select("catalog-source").set_onchange(Some(refresh.unchecked_ref()));
    }
    search.set_oninput(Some(refresh.unchecked_ref()));
    let down = Closure::<dyn Fn(KeyboardEvent)>::new(move |event: KeyboardEvent| {
        if event.key() == "ArrowDown" {
            event.prevent_default();
            let _ = list.focus();
        }
    });
    search.set_onkeydown(Some(down.into_js_value().unchecked_ref()));
    catalog.fetch(false);
    form.execute(
        move |_, _| {
            let selected = catalog.choice();
            async move { selected.map(Submitted::Finish) }
        },
        move |mut choice| {
            if target["role"] == "humanizer" {
                let model = json!({"providerId":choice["providerId"],"modelId":choice["id"]});
                Form::new(
                    tr("Humanizer-Modell", "Humanizer model"),
                    tr("Speichern", "Save"),
                    HUMANIZER,
                    json!({"input":{"model":model}}),
                )
                .note(text(&choice, "id"))
                .show(|_| humanizer());
                return;
            }
            let saved = &target["current"];
            choice["reasoningLevel"] = if zentrale_engine::models::same(&choice, saved) {
                saved["reasoningLevel"].clone()
            } else if target["role"] == "approver" {
                json!("low")
            } else if draft {
                json!("")
            } else {
                json!("default")
            };
            effort_form(target.clone(), &choice);
        },
    );
}

pub(super) fn draft(target: &Value, choice: &Value) {
    let mut form = Form::new(
        text(target, "title"),
        tr("Auswahl übernehmen", "Apply selection"),
        "",
        json!({}),
    )
    .note(&describe(choice));
    if rows(choice, "reasoningLevels").is_empty() {
        form=form.note(tr(
            "Die unterstützten Denkstufen sind unbekannt. Der Anbieter kann einzelne Werte ablehnen.",
            "Supported effort levels are unknown. The provider may reject some values.",
        ));
    }
    let choice = choice.clone();
    form.effort("level",tr("Denkintensität","Reasoning effort"),&choice)
        .show(move|args| {
            let level=if args["level"]=="default" && text(&choice,"reasoningLevel").is_empty() {
                ""
            }else{
                text(&args,"level")
            };
            let selected=json!({"modelId":choice["id"], "providerId":choice["providerId"], "reasoningLevel":level});
            forms::panel().set_return_value(&json!({"model":choice,"choice":selected}).to_string());
        });
}
