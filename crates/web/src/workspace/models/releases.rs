//! Only the shared release list is editable here. A personal default can
//! refer to a personal provider without publishing it to the installation.
use super::*;
use forms::{Submitted, append};
use zentrale_engine::models::{normalize, same};

const READ: &str = "modelPresetPolicy";
const PERSONAL: &str = "setPersonalModelDefaults";
const ALL: &str = "setModelPresetPolicy";

pub fn open(personal: bool) {
    load(READ, json!({"personal":personal}), move |mut data| {
        let mut policy = data["modelPresetPolicy"].take();
        if policy["configured"] != true {
            let mut list = Vec::new();
            for role in ["main", "approver"] {
                let item = &policy["defaults"][role];
                if same(item, item) && !list.iter().any(|m| same(m, item)) {
                    let model = rows(&policy, "presets")
                        .iter()
                        .find(|model| same(model, item))
                        .unwrap_or(item);
                    list.push(model.clone());
                }
            }
            policy["presets"] = json!(list);
        }
        if personal {
            policy["defaults"] = data["personalModelDefaults"].take();
        }
        let sources = rows(&data, "modelProviders").to_vec();
        edit(Rc::new(sources), policy, personal)
    })
}

pub(in crate::workspace) fn title(model: &Value) -> &str {
    let display = text(model, "displayName");
    if display.is_empty() {
        text(model, "modelId")
    } else {
        zentrale_transcript::model_title(display)
    }
}

fn edit(sources: Rc<Vec<Value>>, draft: Value, personal: bool) {
    let name = |m: &Value| {
        let provider = sources
            .iter()
            .find(|p| p["id"] == m["providerId"])
            .map_or_else(|| text(m, "providerId"), |p| text(p, "name"));
        format!("{}, {provider}", title(m))
    };
    let heading = if personal {
        tr("Meine Modellstandards")
    } else {
        tr("Modellfreigaben")
    };
    let save = if personal { PERSONAL } else { ALL };
    let mut form = Form::new(heading, tr("Speichern"), save, draft.clone()).settings_page();
    let list = rows(&draft, "presets");
    let available = sources.iter().any(|p| (p["personal"] == true) == personal);
    let add = tr("Modell freigeben");
    let main = tr("Standardmodell");
    let defaults = append(&form.controls, "div", "");
    defaults.set_class_name("model-defaults");
    for (field, role, label) in [
        ("defaults.main", "main", main),
        ("defaults.approver", "approver", tr("Automatische Prüfung")),
    ] {
        let current = &draft["defaults"][role];
        let empty = if personal {
            tr("Globaler Standard")
        } else if role == "main" {
            tr("Nicht festgelegt")
        } else {
            tr("Gesprächsmodell mit wenig Denkaufwand")
        };
        let mut options = vec![(empty.to_string(), json!({}))];
        for m in list {
            let value = if same(m, current) { current } else { m };
            options.push((name(m), value.clone()));
        }
        if same(current, current) && !list.iter().any(|m| same(m, current)) {
            options.push((name(current), current.clone()));
        }
        form = form.select(field, label, options, current);
        let cell = append(&defaults, "div", "");
        let select = form.control::<web_sys::Element>(field);
        let _ = cell.append_child(&select.parent_element().unwrap());
        if personal && available {
            Form::action(&cell, tr("Persönliches Modell"), role);
        }
    }
    if !personal {
        let releases = append(&form.controls, "section", "");
        releases.set_class_name("model-releases");
        let header = append(&releases, "header", "");
        append(&header, "h2", tr("Freigegebene Modelle"));
        if available {
            style_add_button(&Form::action(&header, tr("+ Hinzufügen"), "add"), add);
        } else {
            Form::button(&header, tr("Provider konfigurieren"), providers::server);
        }
        if list.is_empty() {
            append(&releases, "p", tr("Noch keine Modelle freigegeben."));
        }
        for (i, option) in list.iter().enumerate() {
            let row = append(&releases, "div", "");
            row.set_class_name("model-release");
            let description = append(&row, "div", "");
            description.set_class_name("row-description");
            let heading = append(&description, "strong", title(option));
            let id = text(option, "modelId");
            let _ = heading.set_attribute("title", id);
            let source = sources.iter().find(|p| p["id"] == option["providerId"]);
            let provider = source.map_or_else(|| text(option, "providerId"), |p| text(p, "name"));
            let kind = source.map_or_else(|| text(option, "providerKind"), |p| text(p, "kind"));
            let detail = append(&description, "small", &format!("{provider}, "));
            trust(kind, id).append_label(&detail);
            let effort = text(option, "reasoningLevel");
            let level = match effort {
                "low" => tr("Niedrig"),
                "medium" => tr("Mittel"),
                "high" => tr("Hoch"),
                "" | "default" => tr("Provider-Standard"),
                value => value,
            };
            let actions = append(&row, "div", "");
            actions.set_class_name("model-release-actions");
            let change = Form::action(&actions, "", &format!("effort:{i}"));
            let _ = change.set_attribute("data-variant", "quiet");
            let effort = tr("Denkintensität ändern");
            form_icon(
                &change,
                Glyph::Brain,
                &format!("{effort} ({level})"),
                &format!("{effort}, {} ({level})", name(option)),
            );
            let remove = tr("Entfernen");
            let button = Form::action(&actions, "", &i.to_string());
            let _ = button.set_attribute("data-variant", "quiet");
            form_icon(
                &button,
                Glyph::Trash,
                remove,
                &format!("{remove}, {}", name(option)),
            );
        }
    }
    form.execute(move|mut draft,action|{
        let sources=sources.clone();
        async move {
            if action.is_empty(){
                let vars=if personal{json!({"defaults":draft["defaults"]})}else{
                    json!({"revision":draft["revision"].as_i64().unwrap_or_default(),"defaults":draft["defaults"],"presets":draft["presets"]})
                };
                return crate::browser::post(save,vars).await.map(Submitted::Finish)
            }
            if let Ok(index)=action.parse::<usize>(){
                let remove=draft["presets"][index].clone();
                normalize(&mut draft,Some((&remove,false))).ok_or("Ungültiges Modell")?;
                return Ok(Submitted::Update(Box::new(move||edit(sources,draft,personal))));
            }
            if let Some(index) = action.strip_prefix("effort:").and_then(|value| value.parse::<usize>().ok()) {
                let mut model = draft["presets"][index].clone();
                model["id"] = model["modelId"].clone();
                model["name"] = json!(title(&model));
                return Ok(Submitted::Update(Box::new(move || {
                    forms::child(
                        || catalog::draft(&json!({"title":tr("Denkintensität")}), &model),
                        move |raw| {
                            let Ok(data) = serde_json::from_str::<Value>(&raw) else { return };
                            let mut next = draft.clone();
                            let choice = &data["choice"];
                            next["presets"][index]["reasoningLevel"] = choice["reasoningLevel"].clone();
                            if same(&next["defaults"]["main"], choice) {
                                next["defaults"]["main"]["reasoningLevel"] = choice["reasoningLevel"].clone();
                            }
                            edit(sources.clone(), next, personal);
                        },
                    );
                })));
            }
            let role=if action=="approver"{"approver"}else{"main"};
            let title=if !personal{add}else if role=="main"{main}else{tr("Automatische Prüfung")};
            let current=if personal{draft["defaults"][role].clone()}else{Value::Null};
            let providers=sources.iter().filter(|p|(p["personal"]==true)==personal).cloned().collect();
            Ok(Submitted::Update(Box::new(move||{
                forms::child(||catalog::open(providers,"",json!({"role":role,"title":title,"current":current})),move|raw|{
                    let Ok(data)=serde_json::from_str::<Value>(&raw)else{return};
                    let mut next=draft.clone();
                    let mut item = data["choice"].clone();
                    item["displayName"] = data["model"]["name"].clone();
                    item["reasoningLevels"] = data["model"]["reasoningLevels"].clone();
                    if personal{next["defaults"][role]=item;}
                    else if normalize(&mut next,Some((&item,true))).is_none(){return}
                    edit(sources.clone(),next,personal)
                })
            })))
        }
    },|_|{});
}
