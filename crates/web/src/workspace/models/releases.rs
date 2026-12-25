//! Only the shared release list is editable here. A personal default can
//! refer to a personal provider without publishing it to the installation.
use super::*;
use forms::{Submitted, append};
use zentrale_engine::models::{normalize, same};

const READ:&str="query($personal:Boolean!){
    modelPresetPolicy{revision configured presets{providerId modelId reasoningLevel}
        defaults{main{providerId modelId reasoningLevel} approver{providerId modelId reasoningLevel}}}
    personalModelDefaults @include(if:$personal){main{providerId modelId reasoningLevel} approver{providerId modelId reasoningLevel}}
    modelProviders(includePersonal:$personal){id name kind personal}}";
const PERSONAL: &str =
    "mutation($defaults:ModelDefaultsInput!){setPersonalModelDefaults(defaults:$defaults)}";
const ALL: &str =
    "mutation($revision:Int!,$presets:[ModelChoiceInput!]!,$defaults:ModelDefaultsInput!){
    setModelPresetPolicy(revision:$revision,presets:$presets,defaults:$defaults)}";

pub fn open(personal: bool) {
    load(READ, json!({"personal":personal}), move |mut data| {
        let mut policy = data["modelPresetPolicy"].take();
        if policy["configured"] != true {
            let mut list = Vec::new();
            for role in ["main", "approver"] {
                let item = &policy["defaults"][role];
                if same(item, item) && !list.iter().any(|m| same(m, item)) {
                    list.push(item.clone());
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

fn edit(sources: Rc<Vec<Value>>, draft: Value, personal: bool) {
    let name = |m: &Value| {
        let mut item = m.clone();
        if let Some(p) = sources.iter().find(|p| p["id"] == m["providerId"]) {
            item["providerKind"] = p["kind"].clone();
            item["providerName"] = p["name"].clone();
        }
        describe(&item)
    };
    let title = if personal {
        tr("Persönliche Modellstandards")
    } else {
        tr("Modellfreigaben und Standards")
    };
    let save = if personal { PERSONAL } else { ALL };
    let mut form = Form::new(title, tr("Speichern"), save, draft.clone());
    let list = rows(&draft, "presets");
    let available = sources.iter().any(|p| (p["personal"] == true) == personal);
    let add = tr("Modell freigeben");
    let main = tr("Standardmodell");
    if !personal {
        form=form.note(tr("Eine Freigabe gilt für alle Denkstufen. Wähle das Modell erneut aus, um die Voreinstellung zu ändern."));
        if draft["configured"] != true {
            form = form.note(crate::appearance::variant(
                "Bisherige Standards gelten, bis du die Freigaben speicherst.",
                "Existing defaults apply until you save the releases.",
            ));
        }
        for (i, option) in list.iter().enumerate() {
            let row = append(&form.controls, "div", "");
            let label = name(option);
            append(&row, "span", &label);
            let remove = tr("Entfernen");
            let button = Form::action(&row, remove, &i.to_string());
            let _ = button.set_attribute("aria-label", &format!("{remove} · {label}"));
        }
        if available {
            Form::action(&form.controls, add, "add");
        } else {
            form = form.secondary(tr("Provider konfigurieren"), || {
                providers::list(String::new())
            });
        }
    }
    for (field, role, label) in [
        ("defaults.main", "main", main),
        ("defaults.approver", "approver", "Auto-Approver"),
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
            options.push((name(value), value.clone()));
        }
        if same(current, current) && !list.iter().any(|m| same(m, current)) {
            options.push((name(current), current.clone()));
        }
        form = form.select(field, label, options, current);
        if personal && available {
            Form::action(&form.controls, tr("Persönliches Modell"), role);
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
            let role=if action=="approver"{"approver"}else{"main"};
            let title=if !personal{add}else if role=="main"{main}else{"Auto-Approver"};
            let current=if personal{draft["defaults"][role].clone()}else{Value::Null};
            let providers=sources.iter().filter(|p|(p["personal"]==true)==personal).cloned().collect();
            Ok(Submitted::Update(Box::new(move||{
                forms::child(||catalog::open(providers,"",json!({"role":role,"title":title,"current":current})),move|raw|{
                    let Ok(data)=serde_json::from_str::<Value>(&raw)else{return};
                    let mut next=draft.clone();
                    let item=&data["choice"];
                    if personal{next["defaults"][role]=item.clone();}
                    else if normalize(&mut next,Some((item,true))).is_none(){return}
                    edit(sources.clone(),next,personal)
                })
            })))
        }
    },|_|{});
}
