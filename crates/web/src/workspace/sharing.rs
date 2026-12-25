//! Select the current transcript by default. Editing a shared working
//! directory always requires an explicit grant covering its conversations.
use super::*;
use forms::{rows, text};

impl Workspace {
    pub(super) fn share(&mut self) {
        if let Some(agent) = &self.chat.agent {
            members(agent.id.clone());
        }
    }
}

pub(super) fn archive(id: &str, name: &str, pending: bool) {
    let title = if crate::appearance::current().english {
        format!("Archive {name}")
    } else {
        format!("{name} archivieren")
    };
    let action = if pending {
        tr("Aufräumen wiederholen")
    } else {
        tr("Archivieren")
    };
    Form::new(&title,action,"mutation($id:String!){archiveProject(projectId:$id)}",json!({"id":id}))
        .note(tr("Laufende Unterhaltungen und Jobs werden gestoppt. Alle zugehörigen Unterhaltungen bleiben lesbar."))
        .note(tr("Wenn alle Git-Arbeitskopien sauber sind, werden VMs und Projektdaten auf den Fernmaschinen entfernt."))
        .save()
}

pub(super) fn members(id: String) {
    forms::load(
        "query($id:String!){conversationShares(agentId:$id){username name permission partial}}",
        json!({"id":id}),
        move |data| {
            let mut options = vec![(tr("Person hinzufügen").to_owned(), Value::Null)];
            options.extend(rows(&data, "conversationShares").iter().map(|m| {
                let mode = if m["partial"] == true {
                    tr("Je nach Chat")
                } else if m["permission"] == "reader" {
                    crate::appearance::variant("Nur lesen", "Read only")
                } else {
                    tr("Bearbeiten")
                };
                (
                    format!("{} @{} · {mode}", text(m, "name"), text(m, "username")),
                    m.clone(),
                )
            }));
            Form::new(
                tr("Unterhaltung teilen"),
                crate::appearance::variant("Weiter", "Next"),
                "",
                json!({}),
            )
            .choose(tr("Person"), options, move |user| edit(&id, user));
        },
    );
}

fn edit(id: &str, user: Value) {
    let name = text(&user, "username");
    let mut form = Form::new(
        tr("Zugriff auf die Unterhaltung"),
        tr("Speichern"),
        "mutation($id:String!,$username:String!,$permission:String!,$related:Boolean!){setConversationShare(agentId:$id,username:$username,permission:$permission,related:$related)}",
        json!({"id":id,"username":name}),
    );
    let mut choices = vec![
        (
            crate::appearance::variant("Nur lesen", "Read only").to_owned(),
            json!(["reader", false]),
        ),
        (
            tr("Alle zugehörigen Chats lesen").to_owned(),
            json!(["reader", true]),
        ),
        (
            tr("Alle zugehörigen Chats bearbeiten").to_owned(),
            json!(["editor", true]),
        ),
    ];
    if name.is_empty() {
        form = form.field("username", tr("Benutzername"), "text", "");
    } else {
        form = form.note(name);
        if user["permission"] != "" {
            choices.push((tr("Zugriff entfernen").into(), json!(["", false])));
        }
        choices.push((
            tr("Zugriff auf alle zugehörigen Chats entfernen").into(),
            json!(["", true]),
        ));
        choices.insert(0, (tr("Auswählen …").into(), Value::Null));
    }
    form.note(tr("„Nur lesen“ gilt für diesen Verlauf. Wer alle zugehörigen Chats bearbeiten darf, kann auch Befehle im gemeinsamen Arbeitsverzeichnis ausführen."))
        .select("mode",tr("Zugriff"),choices,&Value::Null)
        .prepare(|args|{
            let mode=args.as_object_mut().unwrap().remove("mode").unwrap_or_default();
            if mode.is_null(){
                return Err(tr("Wähle den gewünschten Zugriff.").into());
            }
            args["permission"]=mode[0].clone();
            args["related"]=mode[1].clone();
            Ok(())
        })
        .save()
}
