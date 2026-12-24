//! Apply a choice to every conversation on a shared disk. A partial grant
//! always needs an explicit new choice before changing other conversations.
use super::*;
use crate::browser::label;
use forms::{rows, text};

#[wasm_bindgen]
pub fn workspace_dialog(id: &str, name: &str, share: bool, pending: bool) {
    forms::mount();
    if share {
        members(id.into())
    } else {
        archive(id, name, pending)
    }
}

impl Workspace {
    pub(super) fn share(&mut self) {
        if let Some(agent) = &self.chat.agent {
            members(agent.project_id.clone());
        }
    }
}

pub(super) fn archive(id: &str, name: &str, pending: bool) {
    let title = format!("{} · {name}", label("Archivieren", "Archive"));
    let action = if pending {
        label("Aufräumen wiederholen", "Retry cleanup")
    } else {
        label("Archivieren", "Archive")
    };
    Form::new(&title,action,"mutation($id:String!){archiveProject(projectId:$id)}",json!({"id":id}))
        .note(label("Laufende Unterhaltungen und Jobs werden gestoppt. Alle zugehörigen Unterhaltungen bleiben lesbar.",
                    "Running conversations and jobs will stop. All related conversations will remain readable."))
        .note(label("Wenn alle Git-Arbeitskopien sauber sind, werden die VMs und Daten auf den Fernmaschinen entfernt.",
                    "Once all Git working copies are clean, the VMs and remote data will be removed."))
        .save()
}

fn members(id: String) {
    forms::load(
        "query($id:String!){projectMembers(projectId:$id){username name readOnly partial}}",
        json!({"id":id}),
        move |data| {
            let mut options = vec![(
                label("Mitglied hinzufügen", "Add member").to_owned(),
                Value::Null,
            )];
            options.extend(rows(&data, "projectMembers").iter().map(|m| {
                let mode = if m["partial"] == true {
                    label("Je nach Chat", "Varies by chat")
                } else if m["readOnly"] == true {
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
                label(
                    "Zugehörige Unterhaltungen teilen",
                    "Share related conversations",
                ),
                label("Weiter", "Next"),
                "",
                json!({}),
            )
            .choose(label("Mitglied", "Member"), options, move |user| {
                edit(&id, user)
            });
        },
    );
}

fn edit(id: &str, user: Value) {
    let name = text(&user, "username");
    let mut form = Form::new(
        label(
            "Zugriff auf alle zugehörigen Unterhaltungen",
            "Access to all related conversations",
        ),
        label("Speichern", "Save"),
        "mutation($id:String!,$username:String!,$add:Boolean!,$readOnly:Boolean!){setProjectMember(projectId:$id,username:$username,add:$add,readOnly:$readOnly)}",
        json!({"id":id,"username":name}),
    );
    let mut options = vec![
        (label("Nur lesen", "Read only").to_owned(), json!("read")),
        (label("Bearbeiten", "Edit").to_owned(), json!("write")),
    ];
    if name.is_empty() {
        form = form.field("username", label("Benutzername", "Username"), "text", "");
    } else {
        form = form.note(name);
        options.push((
            label("Zugriff entfernen", "Remove access").into(),
            json!("remove"),
        ));
    }
    let current = if user["partial"] == true {
        options.insert(0, (label("Auswählen …", "Choose …").into(), Value::Null));
        Value::Null
    } else if user["readOnly"] == false {
        json!("write")
    } else {
        json!("read")
    };
    let note = label(
        "Mit „Bearbeiten“ kann die Person auch Befehle im gemeinsamen Arbeitsverzeichnis ausführen.",
        "Edit access also lets this person run commands in the shared working directory.",
    );
    form.note(note)
        .select("mode", label("Zugriff", "Access"), options, &current)
        .prepare(|args| {
            let mode = args
                .as_object_mut()
                .unwrap()
                .remove("mode")
                .unwrap_or_default();
            if mode.is_null() {
                return Err(label(
                    "Wähle den Zugriff für alle Chats.",
                    "Choose access for all chats.",
                )
                .into());
            }
            args["add"] = json!(mode != "remove");
            args["readOnly"] = json!(mode == "read");
            Ok(())
        })
        .save()
}
