use super::*;
use forms::{load, rows, text};

const SAVE: &str = "mutation($agent:String!,$role:String!,$choice:ModelChoiceInput!){
    setConversationModel(agentId:$agent,role:$role,choice:$choice)}";
const CHOICES:&str="query($id:String!,$project:String!) {
    conversationModels(agentId:$id){main{modelId providerId reasoningLevel} approver{modelId providerId reasoningLevel}}
    conversationModelPresets(agentId:$id){modelId providerId reasoningLevel displayName providerName}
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
                if role == "main" {
                    for choice in rows(&data, "conversationModelPresets") {
                        let label = format!(
                            "{} · {} · {}",
                            text(choice, "providerName"),
                            text(choice, "modelId"),
                            text(choice, "reasoningLevel")
                        );
                        options.push((label,json!({"providerId":choice["providerId"],"modelId":choice["modelId"],"reasoningLevel":choice["reasoningLevel"]})));
                    }
                }
                for provider in rows(&data, "modelProviders") {
                    if role == "approver"
                        && provider["id"] != data["conversationModels"]["main"]["providerId"]
                    {
                        continue;
                    }
                    if role == "main" && !presets.is_null() && provider["personal"] != true {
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
                        let mut values=target.clone();
                        values["choice"]=args["source"].clone();
                        Form::new("Modell übernehmen?","Übernehmen",SAVE,values)
                            .note(text(&args["source"],"modelId")).save();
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
                let mut args=target.clone();
                args["choice"]=json!({"providerId":filter["provider"],"modelId":model["id"]});
                let levels=std::iter::once(("Standard".to_string(),json!("default"))).chain(
                    rows(model,"reasoningLevels").iter().filter(|v|*v!="default").map(|v|(v.as_str().unwrap_or("").to_string(),v.clone())));
                Form::new(text(model,"id"),"Übernehmen",SAVE,args).select("choice.reasoningLevel","Denkaufwand",levels,&json!("default")).save()
            });
        })
}
