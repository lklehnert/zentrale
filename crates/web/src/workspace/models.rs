use super::*;
use forms::{load, rows, text};

const SAVE: &str = "mutation($agent:String!,$role:String!,$choice:ModelChoiceInput!){
    setConversationModel(agentId:$agent,role:$role,choice:$choice)}";
const CHOICES:&str="query($id:String!,$project:String!) {
    conversationModels(agentId:$id){main{modelId providerId providerKind reasoningLevel reasoningLevels} approver{modelId providerId providerKind reasoningLevel reasoningLevels}}
    conversationModelPresets(agentId:$id){modelId providerId reasoningLevel reasoningLevels providerKind displayName providerName}
    modelProviders(projectId:$project,includePersonal:true){id name personal}}";

impl Workspace {
    pub(super) fn model(&mut self, role: &'static str) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let agent = agent.id.clone();
        let project = self
            .chat
            .project
            .as_ref()
            .map(|p| p.id.clone())
            .unwrap_or_default();
        load(
            CHOICES,
            json!({"id":agent,"project":project}),
            move |data| {
                let current = &data["conversationModels"][role];
                let presets = &data["conversationModelPresets"];
                let mut options = vec![];
                {
                    for choice in rows(&data, "conversationModelPresets") {
                        if role == "approver"
                            && choice["providerId"]
                                != data["conversationModels"]["main"]["providerId"]
                        {
                            continue;
                        }
                        let label = format!(
                            "{} · {} · {}",
                            text(choice, "providerName"),
                            text(choice, "modelId"),
                            trust(text(choice, "providerKind")).0
                        );
                        options.push((label, choice.clone()));
                    }
                }
                for provider in rows(&data, "modelProviders") {
                    if role == "approver"
                        && provider["id"] != data["conversationModels"]["main"]["providerId"]
                    {
                        continue;
                    }
                    if !presets.is_null() && provider["personal"] != true {
                        continue;
                    }
                    options.push((
                        format!("Katalog · {}", text(provider, "name")),
                        provider["id"].clone(),
                    ));
                }
                if options.is_empty() {
                    Form::new("Modellauswahl", "Schließen", "", json!({}))
                        .note("Keine Modelle für diese Unterhaltung verfügbar.")
                        .save();
                    return;
                }
                let target = json!({"agent":agent,"role":role});
                let hint = format!("Aktuell ausgewählt · {}", text(current, "modelId"));
                Form::new(if role=="main" {"Modell"}else{"Prüfmodell"},"Weiter","",json!({})).note(&hint)
                .select("source","Modell oder Katalog",options,current).show(move |args|{
                    if let Some(id)=args["source"].as_str(){
                        let (project,provider,target)=(project.clone(),id.to_owned(),target.clone());
                        Form::new("Modellkatalog","Suchen","",json!({})).field("query","Name oder ID","search","").show(move |values|{
                            catalog(target.clone(),json!({"project":project,"provider":provider,"search":values["query"],"offset":0}));
                        });
                    }else{
                        let choice=&args["source"];
                        let mut selected=choice.clone();
                        if role=="approver" {selected["reasoningLevel"]=json!("low");}
                        effort_form(target.clone(),&selected);
                    }
                });
            },
        );
    }
}

fn catalog(target: Value, filter: Value) {
    load("query($provider:String!,$project:String!,$search:String!,$offset:Int!){
        models(providerId:$provider,projectId:$project,search:$search,offset:$offset,limit:100){id name reasoningLevels}}",
        filter.clone(),move|data|{
            let models=rows(&data,"models");
            if models.is_empty(){
                Form::new("Modellkatalog","Schließen","",json!({})).note("Keine Treffer.").save();
                return
            }
            let mut options:Vec<_>=models.iter().map(|m|(format!("{} · {}",text(m,"name"),text(m,"id")),m.clone())).collect();
            if models.len()==100 {options.push(("Weitere Modelle …".to_owned(),Value::Null));}
            Form::new("Modellkatalog","Weiter","",json!({})).select("model","Modell",options,&json!(false)).show(move|selection|{
                let model=&selection["model"];
                if model.is_null(){
                    let mut next=filter.clone();
                    next["offset"]=json!(next["offset"].as_i64().unwrap_or_default()+100);
                    catalog(target.clone(),next);
                    return;
                }
                let mut choice=model.clone();
                choice["modelId"]=model["id"].clone();
                choice["providerId"]=filter["provider"].clone();
                choice["reasoningLevel"]=if target["role"]=="approver"{json!("low")}else{json!("default")};
                effort_form(target.clone(),&choice);
            });
        })
}

pub(super) fn trust(kind: &str) -> (&'static str, u32) {
    use zentrale_engine::provider::{Transport, profile};
    if kind == "redpill" {
        return ("TEE am Gateway", 0x74531b);
    }
    if profile(kind).is_some_and(|p| p.transport == Transport::Encrypted) {
        ("TEE-Prüfung erforderlich", TEAL)
    } else {
        ("Kein TEE-Nachweis", 0x9b4424)
    }
}

fn effort_form(mut target: Value, choice: &Value) {
    let levels = rows(choice, "reasoningLevels");
    let mut options: Vec<_> = levels
        .iter()
        .filter_map(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .map(|level| (level.to_string(), json!(level)))
        .collect();
    let current = text(choice, "reasoningLevel");
    if options.is_empty() {
        options.extend(
            ["default", "low", "medium", "high", "xhigh"]
                .into_iter()
                .map(|l| (l.to_string(), json!(l))),
        );
    }
    let initial = options
        .iter()
        .find(|(_, v)| v == current)
        .unwrap_or(&options[0])
        .1
        .clone();
    target["choice"] = json!({"modelId":choice["modelId"],"providerId":choice["providerId"]});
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
