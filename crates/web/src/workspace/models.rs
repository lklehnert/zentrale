use super::*;
use forms::{load, rows, text};

const SAVE: &str = "mutation($agent:String!,$role:String!,$choice:ModelChoiceInput!){
    setConversationModel(agentId:$agent,role:$role,choice:$choice)}";
const RELEASE: &str = "mutation($choice:ModelChoiceInput!,$enabled:Boolean!,$default:Boolean!){
    setModelRelease(choice:$choice,enabled:$enabled,default:$default)}";
const CHOICES:&str="query($id:String!,$project:String!) {
    conversationModels(agentId:$id){main{modelId providerId providerKind reasoningLevel reasoningLevels} approver{modelId providerId providerKind reasoningLevel reasoningLevels}}
    conversationModelPresets(agentId:$id){modelId providerId reasoningLevel reasoningLevels providerKind providerName}
    modelProviders(projectId:$project,includePersonal:true){id name kind personal}}";

const RELEASES: &str = "{modelPresetPolicy(scope:\"chat\"){
    presets{modelId providerId providerKind providerName reasoningLevel reasoningLevels}
    defaults{main{modelId providerId reasoningLevel}}}
    modelProviders{id name kind}}";

impl Workspace {
    pub(super) fn model(&mut self, role: &'static str) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let project = self
            .chat
            .project
            .as_ref()
            .map(|p| p.id.clone())
            .unwrap_or_default();
        let target = json!({"role":role,"agent":agent.id});
        load(
            CHOICES,
            json!({"id":agent.id,"project":project}),
            move |data| picker(data, target, project),
        );
    }
}

pub(super) fn releases() {
    load(RELEASES, json!({}), |data| {
        picker(data, json!({"role":"release"}), String::new())
    });
}

fn picker(data: Value, target: Value, project: String) {
    use zentrale_engine::models::same;
    let role = text(&target, "role");
    let admin = role == "release";
    let review = role == "approver";
    let (presets, current) = if admin {
        let policy = &data["modelPresetPolicy"];
        (&policy["presets"], &policy["defaults"]["main"])
    } else {
        (
            &data["conversationModelPresets"],
            &data["conversationModels"][role],
        )
    };
    let allowed = |id: &Value| !review || *id == data["conversationModels"]["main"]["providerId"];
    let mut options = Vec::new();
    let mut selection = Value::Null;
    for choice in presets
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| allowed(&v["providerId"]))
    {
        let mut item = choice.clone();
        let selected = same(choice, current);
        if admin {
            item["default"] = json!(selected);
        }
        if selected {
            item["reasoningLevel"] = current["reasoningLevel"].clone();
            selection = item.clone();
        } else if review {
            item["reasoningLevel"] = json!("low");
        }
        let label = format!(
            "{} · {} · {}",
            text(choice, "providerName"),
            text(choice, "modelId"),
            trust(text(choice, "providerKind")).0
        );
        options.push((label, item));
    }
    for provider in rows(&data, "modelProviders") {
        if !allowed(&provider["id"])
            || (!admin && !presets.is_null() && provider["personal"] != true)
        {
            continue;
        }
        let label = format!(
            "Katalog · {} · {}",
            text(provider, "name"),
            trust(text(provider, "kind")).0
        );
        options.push((label, provider.clone()));
    }
    if review && !options.is_empty() {
        options.push((
            "Gesprächsmodell mit wenig Denkaufwand verwenden".into(),
            json!({"auto":true}),
        ));
    }
    let title = match role {
        "release" => "Modellfreigaben",
        "approver" => "Prüfmodell",
        _ => "Modell",
    };
    if options.is_empty() {
        actions::inspect(title, "Keine Modelle für diese Auswahl verfügbar.");
        return;
    }
    let mut form = Form::new(title, "Weiter", "", json!({}));
    if admin {
        form = form
            .note("Gib ein Modell einmal frei. Alle können danach selbst den Denkaufwand wählen.");
    }
    if !text(current, "modelId").is_empty() {
        form = form.note(&format!("Aktuell · {}", text(current, "modelId")));
    }
    form.select("source", "Modell oder Katalog", options, &selection)
        .show(move |mut args| {
            let source = args["source"].take();
            if source["auto"] == true {
                let mut vars = target.clone();
                vars["choice"] = json!({"providerId":"","modelId":"","reasoningLevel":""});
                Form::new("Automatische Prüfung", "Übernehmen", SAVE, vars)
                    .note("Das Prüfmodell folgt dem Gesprächsmodell mit wenig Denkaufwand.")
                    .save();
            } else if source["modelId"].is_string() {
                effort_form(target.clone(), &source);
            } else {
                let filter = json!({"project":project,"provider":source["id"],"offset":0});
                let mut next = target.clone();
                next["kind"] = source["kind"].clone();
                Form::new("Modellkatalog", "Suchen", "", filter)
                    .field("search", "Name oder ID", "search", "")
                    .show(move |values| catalog(next.clone(), values));
            }
        });
}

fn catalog(target: Value, filter: Value) {
    const QUERY:&str="query($provider:String!,$project:String!,$search:String!,$offset:Int!){
        models(providerId:$provider,projectId:$project,search:$search,offset:$offset,limit:100){id name reasoningLevels}}";
    load(QUERY, filter.clone(), move |data| {
        let models = rows(&data, "models");
        if models.is_empty() {
            actions::inspect("Modellkatalog", "Keine Treffer.");
            return;
        }
        let assurance = trust(text(&target, "kind")).0;
        let mut options: Vec<_> = models
            .iter()
            .map(|m| {
                (
                    format!("{} · {} · {assurance}", text(m, "name"), text(m, "id")),
                    m.clone(),
                )
            })
            .collect();
        if models.len() == 100 {
            options.push(("Weitere Modelle …".to_owned(), Value::Null));
        }
        Form::new("Modellkatalog", "Weiter", "", json!({})).choose(
            "Modell",
            options,
            move |mut choice| {
                if choice.is_null() {
                    let mut next = filter.clone();
                    next["offset"] = json!(next["offset"].as_i64().unwrap_or_default() + 100);
                    catalog(target.clone(), next);
                    return;
                }
                choice["modelId"] = choice["id"].clone();
                choice["providerId"] = filter["provider"].clone();
                let mut dest = target.clone();
                choice["providerKind"] = dest["kind"].take();
                dest.as_object_mut().unwrap().remove("kind");
                choice["reasoningLevel"] = if dest["role"] == "approver" {
                    json!("low")
                } else {
                    json!("default")
                };
                effort_form(dest, &choice);
            },
        );
    })
}

pub(super) fn trust(kind: &str) -> (&'static str, u32) {
    use zentrale_engine::provider::{Transport, profile};
    if kind == "redpill" {
        return ("TEE bis zum Gateway", 0x74531b);
    }
    if profile(kind).is_some_and(|p| p.transport == Transport::Encrypted) {
        ("TEE-Prüfung erforderlich", TEAL)
    } else {
        ("Kein TEE-Nachweis", 0x9b4424)
    }
}

pub(super) fn effort_options(levels: &[Value]) -> Vec<(String, Value)> {
    let mut options: Vec<_> = levels
        .iter()
        .filter_map(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .map(|level| (level.to_string(), json!(level)))
        .collect();
    if options.is_empty() {
        options.extend(
            ["default", "low", "medium", "high", "xhigh"]
                .into_iter()
                .map(|l| (l.to_string(), json!(l))),
        );
    }
    options
}

fn effort_form(mut target: Value, choice: &Value) {
    let current = text(choice, "reasoningLevel");
    let options = effort_options(rows(choice, "reasoningLevels"));
    let initial = options
        .iter()
        .find(|(_, v)| v == current)
        .unwrap_or(&options[0])
        .1
        .clone();
    target["choice"] = json!({"modelId":choice["modelId"],"providerId":choice["providerId"]});
    if target["role"] == "release" {
        let args = json!({"choice":target["choice"],"default":choice["default"]==true});
        let mut form = Form::new("Freigabe und Standard", "Speichern", RELEASE, args)
            .note(&format!(
                "{} · {}",
                text(choice, "modelId"),
                trust(text(choice, "providerKind")).0
            ))
            .check("enabled", "Für Unterhaltungen freigeben", true)
            .select(
                "choice.reasoningLevel",
                "Voreinstellung für den Denkaufwand",
                options,
                &initial,
            );
        if choice["default"] == true {
            form = form.note("Dieses Modell ist der Standard für neue Unterhaltungen.");
        } else {
            form = form.check(
                "default",
                "Als Standard für neue Unterhaltungen verwenden",
                false,
            );
        }
        form.save();
        return;
    }
    let title = if target["role"] == "approver" {
        "Automatische Prüfung"
    } else {
        "Denkaufwand"
    };
    Form::new(title, "Übernehmen", SAVE, target)
        .note(text(choice, "modelId"))
        .select("choice.reasoningLevel", "Stufe", options, &initial)
        .save();
}

impl Workspace {
    pub(super) fn thinking(&self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let agent = agent.id.clone();
        load(
            "query($id:String!){conversationModels(agentId:$id){main{modelId providerId reasoningLevel reasoningLevels}}}",
            json!({"id":agent}),
            move |data| {
                let model = &data["conversationModels"]["main"];
                if text(model, "modelId").is_empty() {
                    super::actions::inspect(
                        "Denkaufwand",
                        "Wähle zuerst mit /model ein Modell aus.",
                    );
                    return;
                }
                effort_form(json!({"agent":agent,"role":"main"}), model)
            },
        );
    }
}
