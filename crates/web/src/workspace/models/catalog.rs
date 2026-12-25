use super::*;
use crate::workspace::catalog::{Catalog, Row, select};
const QUERY: &str = "query($providerId:String!,$projectId:String!,$search:String!,$offset:Int!){
        models(providerId:$providerId,projectId:$projectId,search:$search,offset:$offset,limit:100){
        id name contextWindow reasoningLevels inputPrice outputPrice cachedPrice pricesKnown}}";

struct Models {
    project: String,
    sources: Vec<Value>,
    current: Value,
}

impl Models {
    fn source(&self) -> &Value {
        let index = if self.sources.len() == 1 {
            0
        } else {
            select("catalog-source").selected_index() as usize
        };
        &self.sources[index]
    }
}
impl Catalog for Models {
    fn query(&self, search: &str, offset: u64) -> (&'static str, Value) {
        (
            QUERY,
            json!({"providerId":self.source()["id"],"search":search,"projectId":self.project,"offset":offset}),
        )
    }
    fn page(&self, data: &Value, offset: u64) -> (Vec<Row>, Option<u64>) {
        let rows = rows(data, "models");
        let source = self.source();
        let items = rows
            .iter()
            .map(|entry| {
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

                let selected = entry["id"] == self.current["modelId"]
                    && source["id"] == self.current["providerId"];
                let mut model = entry.clone();
                model["providerId"] = source["id"].clone();
                model["providerKind"] = source["kind"].clone();
                model["providerName"] = source["name"].clone();
                model["modelId"] = model["id"].clone();

                Row {
                    label,
                    value: model,
                    selected,
                }
            })
            .collect();
        (items, (rows.len() == 100).then_some(offset + 100))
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

    Models {
        sources,
        project: project.into(),
        current: target["current"].clone(),
    }
    .present(
        form,
        tr("Modelle suchen", "Search models"),
        tr("Sprachmodelle", "Language models"),
        move |mut choice| {
            if target["role"] == "metadata" {
                return metadata(&choice);
            }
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
