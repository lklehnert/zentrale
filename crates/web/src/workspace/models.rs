use super::*;
use crate::browser::label as tr;
use forms::{load, rows, text};
use zentrale_engine::provider::hosted;

const SAVE: &str = "mutation($agentId:String!,$role:String!,$choice:ModelChoiceInput!){
    setConversationModel(agentId:$agentId,role:$role,choice:$choice)}";
const RELEASE: &str = "mutation($choice:ModelChoiceInput!,$enabled:Boolean!,$default:Boolean!){
    setModelRelease(choice:$choice,enabled:$enabled,default:$default)}";
const CHOICES:&str="query($agentId:String!,$projectId:String!) {
    conversationModels(agentId:$agentId){main{modelId providerId providerKind providerName displayName reasoningLevel reasoningLevels} approver{modelId providerId providerKind providerName displayName reasoningLevel reasoningLevels}}
    conversationModelPresets(agentId:$agentId){displayName modelId providerId reasoningLevel reasoningLevels providerKind providerName}
    modelProviders(projectId:$projectId,includePersonal:true){id name kind personal}}";

const RELEASES: &str = "{modelPresetPolicy(scope:\"chat\"){
    presets{modelId providerId providerKind providerName reasoningLevel reasoningLevels}
    defaults{main{modelId providerId reasoningLevel}}}
    modelProviders{id name kind}}";

impl Workspace {
    pub(super) fn model(&mut self, role: &'static str) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        conversation(&agent.id, &agent.project_id, role);
    }
}

pub(super) fn conversation(id: &str, project: &str, role: &str) {
    let target = json!({"agentId":id,"projectId":project,"role":role});
    let project = project.to_owned();
    load(CHOICES, target.clone(), move |data| {
        picker(data, target, project)
    });
}

fn saved(target: &Value) {
    if target["projectId"].is_string() {
        conversation(
            text(target, "agentId"),
            text(target, "projectId"),
            text(target, "role"),
        );
    }
}

fn describe(choice: &Value) -> String {
    let mut parts = Vec::new();
    for key in ["displayName", "modelId", "providerName", "reasoningLevel"] {
        let value = text(choice, key);
        if !value.is_empty() && !parts.contains(&value) {
            parts.push(value)
        }
    }
    if text(choice, "providerName").is_empty() {
        parts.push(text(choice, "providerId"))
    }
    parts.push(trust(text(choice, "providerKind")).0);
    parts.join(" · ")
}

pub(super) fn releases() {
    load(RELEASES, json!({}), |data| {
        picker(data, json!({"role":"release"}), String::new())
    });
}

const PRIVATE: &str = "mutation($choice:ModelChoiceInput!,$search:String!,$key:String){
    savePrivateChatSettings(input:{model:$choice,searchProvider:$search},searchKey:$key){searchProvider}}";

pub(super) fn private_settings() {
    load(
        "{privateChatSettings{model{modelId providerId providerKind reasoningLevel reasoningLevels} searchProvider} modelProviders{id name kind}}",
        json!({}),
        |mut data| {
            let config = data["privateChatSettings"].take();
            let model = &config["model"];
            if !text(model, "modelId").is_empty() {
                data["conversationModels"]["private"] = model.clone();
                data["conversationModelPresets"] = json!([model]);
            }
            picker(
                data,
                json!({"role":"private","search":config["searchProvider"]}),
                String::new(),
            )
        },
    )
}

fn picker(data: Value, target: Value, project: String) {
    use zentrale_engine::models::same;
    let role = text(&target, "role");
    let admin = role == "release";
    let private = role == "private";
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
        options.push((describe(&item), item));
    }
    for provider in rows(&data, "modelProviders") {
        if !allowed(&provider["id"])
            || (!private && !admin && !presets.is_null() && provider["personal"] != true)
        {
            continue;
        }
        let label = format!(
            "{} · {} · {}",
            if provider["personal"] == true {
                tr("Persönlich", "Personal")
            } else {
                tr("Katalog", "Catalog")
            },
            text(provider, "name"),
            trust(text(provider, "kind")).0
        );
        options.push((label, provider.clone()));
    }
    if review {
        options.push((
            tr(
                "Gesprächsmodell mit wenig Denkaufwand verwenden",
                "Use conversation model with low effort",
            )
            .into(),
            json!({"auto":true}),
        ));
    }
    if private && !text(current, "modelId").is_empty() {
        options.push((
            tr("Private Chats deaktivieren", "Disable private chats").to_owned(),
            json!({"disable":true}),
        ));
    }
    let title = match role {
        "private" => tr("Private Chats", "Private chats"),
        "release" => "Modellfreigaben",
        _ => tr("Modelle der Unterhaltung", "Conversation models"),
    };
    if options.is_empty() {
        actions::inspect(
            title,
            tr(
                "Keine Modelle für diese Auswahl verfügbar.",
                "No models are available for this selection.",
            ),
        );
        return;
    }
    let mut form = Form::new(title, tr("Weiter", "Next"), "", json!({}));
    if admin {
        form = form
            .note("Gib ein Modell einmal frei. Alle können danach selbst den Denkaufwand wählen.");
    }
    if private {
        form = form.note(
            tr("Dieses Modell gilt für alle privaten Chats. Ein aktiver VPN-Tunnel ist erforderlich. Es gibt keinen automatischen Anbieterwechsel.", "All private chats use this model. An active VPN tunnel is required. The provider never changes automatically."),
        );
    }
    let chat = !private && !admin;
    if chat {
        let heading = if review {
            tr("Aktives Prüfmodell", "Active reviewer")
        } else {
            tr("Aktives Modell", "Active model")
        };
        let group = forms::append(&form.controls, "section", "");
        group.set_attribute("role", "group").unwrap();
        group.set_attribute("aria-label", heading).unwrap();
        forms::append(&group, "strong", heading);
        let summary = if text(current, "modelId").is_empty() {
            tr("Gesprächsstandard", "Conversation default").to_owned()
        } else {
            describe(current)
        };
        forms::append(&group, "p", &summary);
        let (button, next) = if review {
            (tr("Gesprächsmodell", "Conversation model"), "main")
        } else {
            (tr("Codex-Prüfmodell", "Codex reviewer"), "approver")
        };
        let id = text(&target, "agentId").to_owned();
        let group = project.clone();
        form = form.secondary(button, move || conversation(&id, &group, next));
    } else if !text(current, "modelId").is_empty() {
        form = form.note(&format!(
            "{} · {}",
            tr("Aktuell", "Current"),
            text(current, "modelId")
        ));
    }
    let form = form.select(
        "source",
        tr("Modell oder Katalog", "Model or catalog"),
        options,
        &selection,
    );
    let form = if chat {
        form.searchable("source", tr("Modelle suchen", "Find models"))
    } else {
        form
    };
    form.show(move |mut args| {
        let source = args["source"].take();
        if source["disable"] == true {
            Form::new(
                tr("Private Chats deaktivieren?", "Disable private chats?"),
                tr("Deaktivieren", "Disable"),
                PRIVATE,
                json!({"choice":{},"search":"off"}),
            )
            .save();
        } else if source["auto"] == true {
            let mut vars = target.clone();
            vars["choice"] = json!({"providerId":"","modelId":"","reasoningLevel":""});
            Form::new(
                tr("Automatische Prüfung", "Automatic review"),
                tr("Übernehmen", "Apply"),
                SAVE,
                vars.clone(),
            )
            .note(tr(
                "Das Prüfmodell folgt dem Gesprächsmodell mit wenig Denkaufwand.",
                "The reviewer follows the conversation model with low effort.",
            ))
            .show(move |_| saved(&vars));
        } else if source["modelId"].is_string() {
            effort_form(target.clone(), &source);
        } else {
            search(&source, &project, target.clone());
        }
    });
}

fn search(source: &Value, project: &str, mut target: Value) {
    let filter = json!({"projectId":project,"providerId":source["id"],"offset":0});
    target["kind"] = source["kind"].clone();
    Form::new(
        tr("Modellkatalog", "Model catalog"),
        tr("Suchen", "Search"),
        "",
        filter,
    )
    .field("search", tr("Name oder ID", "Name or ID"), "search", "")
    .show(move |values| catalog(target.clone(), values));
}

const HUMANIZER: &str = "mutation($input:HumanizerSettingsInput!){setHumanizer(input:$input)}";

pub(super) fn humanizer() {
    load(
        "{humanizerSettings{model{modelId providerId} hosted{providerId modelId target}
        spaceUrl spaceEndpoint spaceBatch useHuggingFaceAccount}
        providers(limit:500){id name kind connected modelCount modalModelId}}",
        json!({}),
        humanizer_sources,
    );
}

fn humanizer_sources(mut data: Value) {
    let old = data["humanizerSettings"].take();
    let mut current = Value::Null;
    let mut options = Vec::new();
    let mut summary = tr("Ausgeschaltet", "Off").to_owned();
    for key in ["model", "hosted"] {
        let id = text(&old[key], "providerId");
        if id.is_empty() {
            continue;
        }
        let source = rows(&data, "providers").iter().find(|p| p["id"] == id);
        let name = source.map_or(id, |p| text(p, "name"));
        summary = format!("{} · {}", name, text(&old[key], "modelId"));
        if let Some(p) = source {
            current = p.clone();
        }
    }
    for p in rows(&data, "providers")
        .iter()
        .filter(|p| p["connected"] == true)
    {
        let kind = text(p, "kind");
        let suffix = if hosted(kind) {
            "GPU"
        } else if p["modelCount"].as_u64().unwrap_or_default() > 0 {
            trust(kind).0
        } else {
            continue;
        };
        options.push((format!("{} · {suffix}", text(p, "name")), p.clone()));
    }
    options.push(("Hugging Face Space".to_owned(), json!("space")));
    options.push((tr("Deaktivieren", "Turn off").to_owned(), json!("off")));
    if !text(&old, "spaceUrl").is_empty() {
        current = json!("space");
        summary = format!(
            "{}/{}",
            text(&old, "spaceUrl").trim_end_matches('/'),
            text(&old, "spaceEndpoint").trim_start_matches('/')
        );
    }
    Form::new("Humanizer",tr("Weiter","Next"),"",json!({})).note(&summary)
        .note(tr("Der Humanizer sendet ausdrücklich freigegebene Textstellen an den gewählten Anbieter. Dabei können Kosten entstehen.",
        "The Humanizer sends explicitly authorized passages to the selected provider. Charges may apply."))
        .select("source",tr("Ziel","Destination"),options,&current)
        .show(move|data|{
            let p=&data["source"];
            if p=="off"{
                Form::new(tr("Humanizer deaktivieren?","Turn off Humanizer?"),tr("Deaktivieren","Turn off"),HUMANIZER,json!({"input":{}})).show(|_|humanizer());
            }else if p=="space"{
                let endpoint=text(&old,"spaceEndpoint");
                Form::new("Hugging Face Space",tr("Speichern","Save"),HUMANIZER,json!({"input":{}}))
                    .note(tr("Verwende eine .hf.space-Adresse. Für Stapel muss der Gradio-Endpunkt eine Textliste annehmen und zurückgeben.","Use a .hf.space address. For batches, the Gradio endpoint must accept and return a list of texts."))
                    .field("input.spaceUrl",tr("Space-Adresse","Space address"),"url",text(&old,"spaceUrl"))
                    .field("input.spaceEndpoint",tr("Gradio-Endpunkt","Gradio endpoint"),"text",if endpoint.is_empty(){"predict"}else{endpoint})
                    .check("input.spaceBatch",tr("Textliste in einem Auftrag verarbeiten","Process a list in one job"),old["spaceBatch"]==true)
                    .check("input.useHuggingFaceAccount",tr("Verbundenes Hugging-Face-Konto und dessen ZeroGPU-Kontingent verwenden","Use the connected Hugging Face account and its ZeroGPU quota"),old["useHuggingFaceAccount"]==true)
                    .show(|_|humanizer());
            }else if hosted(text(p,"kind")){
                hosted_humanizer(p,&old["hosted"]);
            }else{search(p,"",json!({"role":"humanizer"}))}
        })
}

pub(super) const HUMANIZER_MODELS: [(&str, &str); 2] = [
    ("Jialin", "jialinyyzz/humanizer"),
    ("Smaug", "abacusai/Smaug-Humanizer"),
];

fn hosted_humanizer(provider: &Value, old: &Value) {
    let saved = provider["id"] == old["providerId"];
    let model = text(provider, "modalModelId");
    let mut form = Form::new(
        "GPU-Humanizer",
        tr("Speichern", "Save"),
        HUMANIZER,
        json!({"hosted":{"providerId":provider["id"],"modelId":model}}),
    )
    .note(text(provider, "name"))
    .note(tr(
        "Der Endpunkt muss den gesamten Stapel in einem Auftrag verarbeiten können.",
        "The endpoint must support the entire batch in one job.",
    ));
    if model.is_empty() {
        form = form.field(
            "hosted.modelId",
            tr("Modell-ID", "Model ID"),
            "text",
            if saved {
                text(old, "modelId")
            } else {
                HUMANIZER_MODELS[0].1
            },
        );
        let list = forms::append(&form.controls, "datalist", "");
        list.set_id("humanizer-models");
        form.control::<web_sys::Element>("hosted.modelId")
            .set_attribute("list", &list.id())
            .unwrap();
        for (name, id) in HUMANIZER_MODELS {
            forms::append(&list, "option", name)
                .set_attribute("value", id)
                .unwrap()
        }
    } else {
        form = form.note(model)
    }
    if provider["kind"] != "modal" {
        form = form.field(
            "hosted.target",
            tr("Modell- oder Deployment-ID", "Model or deployment ID"),
            "text",
            if saved { text(old, "target") } else { "" },
        );
    }
    form.prepare(|args| {
        *args = json!({"input":args.take()});
        Ok(())
    })
    .show(|_| humanizer())
}

fn catalog(target: Value, filter: Value) {
    const QUERY:&str="query($providerId:String!,$projectId:String!,$search:String!,$offset:Int!){
        models(providerId:$providerId,projectId:$projectId,search:$search,offset:$offset,limit:100){id name reasoningLevels}}";
    load(QUERY, filter.clone(), move |data| {
        let models = rows(&data, "models");
        if models.is_empty() {
            actions::inspect(
                tr("Modellkatalog", "Model catalog"),
                tr("Keine Treffer.", "No results."),
            );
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
            options.push((
                tr("Weitere Modelle …", "More models …").to_owned(),
                Value::Null,
            ));
        }
        let form = Form::new(
            tr("Modellkatalog", "Model catalog"),
            tr("Weiter", "Next"),
            "",
            json!({}),
        )
        .select("selection", tr("Modell", "Model"), options, &Value::Null);
        let form = if target["agentId"].is_string() {
            form.searchable("selection", tr("Modelle suchen", "Find models"))
        } else {
            form
        };
        form.show(move |mut result| {
                let mut choice=result["selection"].take();
                if choice.is_null() {
                    let mut next = filter.clone();
                    next["offset"] = json!(next["offset"].as_i64().unwrap_or_default() + 100);
                    catalog(target.clone(), next);
                    return;
                }
                if target["role"]=="humanizer" {
                    Form::new(tr("Humanizer-Modell","Humanizer model"),tr("Speichern","Save"),HUMANIZER,
                        json!({"input":{"model":{"providerId":filter["providerId"],"modelId":choice["id"]}}}))
                        .note(text(&choice,"id")).show(|_|humanizer());
                    return;
                }
                choice["modelId"] = choice["id"].clone();
                choice["providerId"] = filter["providerId"].clone();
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
        return (tr("TEE bis zum Gateway", "TEE up to gateway"), 0x74531b);
    }
    if profile(kind).is_some_and(|p| p.transport == Transport::Encrypted) {
        (
            tr("TEE-Prüfung erforderlich", "TEE verification required"),
            TEAL,
        )
    } else {
        (tr("Kein TEE-Nachweis", "No TEE proof"), 0x9b4424)
    }
}

impl Form {
    fn effort(self, field: &'static str, label: &str, choice: &Value) -> Self {
        let levels = rows(choice, "reasoningLevels");
        let mut options: Vec<_> = levels
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|v| !v.is_empty())
            .map(|level| (level.to_string(), json!(level)))
            .collect();
        if options.is_empty() {
            options.extend(
                std::iter::once("default")
                    .chain(zentrale_engine::effort::LEVELS)
                    .map(|l| (l.to_string(), json!(l))),
            );
        }
        let current = text(choice, "reasoningLevel");
        let initial = options
            .iter()
            .find(|(_, v)| v == current)
            .unwrap_or(&options[0])
            .1
            .clone();
        self.select(field, label, options, &initial)
    }
}

fn effort_form(mut target: Value, choice: &Value) {
    target["choice"] = json!({"modelId":choice["modelId"],"providerId":choice["providerId"]});
    if target["role"] == "private" {
        Form::new(
            tr("Private Chats", "Private chats"),
            tr("Speichern", "Save"),
            PRIVATE,
            json!({"choice":target["choice"]}),
        )
        .note(&format!(
            "{} · {}",
            text(choice, "modelId"),
            trust(text(choice, "providerKind")).0
        ))
        .effort(
            "choice.reasoningLevel",
            tr("Denkaufwand", "Reasoning effort"),
            choice,
        )
        .search_service(&target, true)
        .save();
        return;
    }
    if target["role"] == "release" {
        let args = json!({"choice":target["choice"],"default":choice["default"]==true});
        let mut form = Form::new("Freigabe und Standard", "Speichern", RELEASE, args)
            .note(&format!(
                "{} · {}",
                text(choice, "modelId"),
                trust(text(choice, "providerKind")).0
            ))
            .check("enabled", "Für Unterhaltungen freigeben", true)
            .effort(
                "choice.reasoningLevel",
                "Voreinstellung für den Denkaufwand",
                choice,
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
    Form::new(title, tr("Übernehmen", "Apply"), SAVE, target.clone())
        .note(&describe(choice))
        .effort("choice.reasoningLevel", tr("Stufe", "Effort"), choice)
        .show(move |_| saved(&target));
}

impl Workspace {
    pub(super) fn thinking(&mut self) {
        if let Some(private) = &self.private {
            let session = &private.session;
            let send = private.control();
            let choice = json!({"reasoningLevels":session.levels,"reasoningLevel":session.effort});
            Form::new("Denkaufwand", "Übernehmen", "", json!({}))
                .note(&session.model)
                .effort("effort", "Stufe", &choice)
                .show(move |selection| send(json!({"type":"thinking","text":selection["effort"]})));
            return;
        }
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
                effort_form(json!({"agentId":agent,"role":"main"}), model)
            },
        );
    }
}
