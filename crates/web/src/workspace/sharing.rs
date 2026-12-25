//! Select the current transcript by default. Editing a shared working
//! directory always requires an explicit grant covering its conversations.
use super::*;
use crate::browser::label;
use forms::{rows, text};

impl Workspace {
    pub(super) fn share(&mut self) {
        if let Some(agent) = &self.chat.agent {
            members(agent.id.clone());
        }
    }
}

pub(super) fn archive(id: &str, name: &str, pending: bool) {
    let title = if crate::browser::preference("zentrale-locale", "en") {
        format!("Archive {name}")
    } else {
        format!("{name} archivieren")
    };
    let action = if pending {
        label("Aufräumen wiederholen", "Retry cleanup")
    } else {
        label("Archivieren", "Archive")
    };
    Form::new(&title,action,"mutation($id:String!){archiveProject(projectId:$id)}",json!({"id":id}))
        .note(label("Laufende Unterhaltungen und Jobs werden gestoppt. Alle zugehörigen Unterhaltungen bleiben lesbar.",
                    "Running conversations and jobs will stop. All related conversations will remain readable."))
        .note(label("Wenn alle Git-Arbeitskopien sauber sind, werden VMs und Projektdaten auf den Fernmaschinen entfernt.",
                    "Once all Git working copies are clean, the VMs and remote data will be removed."))
        .save()
}

pub(super) fn members(id: String) {
    forms::load(
        "query($id:String!){conversationShares(agentId:$id){username name permission partial}}",
        json!({"id":id}),
        move |data| {
            let mut options = vec![(
                label("Person hinzufügen", "Add a person").to_owned(),
                Value::Null,
            )];
            options.extend(rows(&data, "conversationShares").iter().map(|m| {
                let mode = if m["partial"] == true {
                    label("Je nach Chat", "Varies by chat")
                } else if m["permission"] == "reader" {
                    label("Nur lesen", "Read only")
                } else {
                    label("Bearbeiten", "Edit")
                };
                (
                    format!("{} @{} · {mode}", text(m, "name"), text(m, "username")),
                    m.clone(),
                )
            }));
            Form::new(
                label("Unterhaltung teilen", "Share conversation"),
                label("Weiter", "Next"),
                "",
                json!({}),
            )
            .choose(label("Person", "Person"), options, move |user| {
                edit(&id, user)
            });
        },
    );
}

fn edit(id: &str, user: Value) {
    let name = text(&user, "username");
    let mut form = Form::new(
        label("Zugriff auf die Unterhaltung", "Conversation access"),
        label("Speichern", "Save"),
        "mutation($id:String!,$username:String!,$permission:String!,$related:Boolean!){setConversationShare(agentId:$id,username:$username,permission:$permission,related:$related)}",
        json!({"id":id,"username":name}),
    );
    let mut choices = vec![
        (
            label("Nur lesen", "Read only").to_owned(),
            json!(["reader", false]),
        ),
        (
            label("Alle zugehörigen Chats lesen", "Read all related chats").to_owned(),
            json!(["reader", true]),
        ),
        (
            label(
                "Alle zugehörigen Chats bearbeiten",
                "Edit all related chats",
            )
            .to_owned(),
            json!(["editor", true]),
        ),
    ];
    if name.is_empty() {
        form = form.field("username", label("Benutzername", "Username"), "text", "");
    } else {
        form = form.note(name);
        if user["permission"] != "" {
            choices.push((
                label("Zugriff entfernen", "Remove access").into(),
                json!(["", false]),
            ));
        }
        choices.push((
            label(
                "Zugriff auf alle zugehörigen Chats entfernen",
                "Remove access to all related chats",
            )
            .into(),
            json!(["", true]),
        ));
        choices.insert(0, (label("Auswählen …", "Choose …").into(), Value::Null));
    }
    form.note(label("„Nur lesen“ gilt für diesen Verlauf. Wer alle zugehörigen Chats bearbeiten darf, kann auch Befehle im gemeinsamen Arbeitsverzeichnis ausführen.",
        "Read only applies to this transcript. Editing all related chats also allows running commands in the shared working directory."))
        .select("mode",label("Zugriff","Access"),choices,&Value::Null)
        .prepare(|args|{
            let mode=args.as_object_mut().unwrap().remove("mode").unwrap_or_default();
            if mode.is_null(){
                return Err(label("Wähle den gewünschten Zugriff.","Choose the access to grant.").into());
            }
            args["permission"]=mode[0].clone();
            args["related"]=mode[1].clone();
            Ok(())
        })
        .save()
}
