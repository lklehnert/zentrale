use super::*;
use forms::{load, rows, text};

pub(super) fn rename(id: &str, name: &str) {
    Form::new(
        tr("Unterhaltung umbenennen"),
        tr("Speichern"),
        "renameAgent",
        json!({"agentId":id}),
    )
    .field("name", "Name", "text", name)
    .save()
}

fn open(id: &str) {
    if valid_id(id) {
        navigate(&Route::Chat(id.into()).path());
    }
}

pub(super) fn inspect(title: &str, body: &str) {
    Form::new(title, tr("Schließen"), "", json!({}))
        .note(body)
        .save();
}

impl Workspace {
    pub(super) fn rename(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        rename(&agent.id, &agent.name)
    }

    pub(super) fn pin(&mut self) {
        if let Some(agent) = &self.chat.agent {
            self.request(
                "setConversationPinned",
                json!({"id":agent.id,"pinned":!agent.chat_pinned}),
            );
        }
    }

    pub(super) fn remove_conversation(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let (id, name) = (agent.id.clone(), agent.name.clone());
        load("agentRemovalBusy", json!({"id":id}), move |data| {
            let busy = data["agentRemovalBusy"] == true;
            let title = if busy {
                tr("Anhalten und löschen?")
            } else {
                tr("Unterhaltung löschen?")
            };
            Form::new(
                title,
                tr("Endgültig löschen"),
                "deleteConversation",
                json!({"id":id,"stop":busy}),
            )
            .note(&format!("»{name}« und den zugehörigen Verlauf entfernen."))
            .show(move |_| navigate(&Route::Home.path()));
        });
    }

    pub(super) fn branch(&mut self, message: &str, edit: bool) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let Some(item) = self.chat.messages.iter().find(|m| m.id == message) else {
            return;
        };
        let mut form = Form::new(
            tr("Neuer Zweig"),
            if edit {
                tr("Speichern und senden")
            } else {
                tr("Abzweigen")
            },
            "branchConversation",
            json!({"id":agent.id,"message":message}),
        );
        if edit {
            form = form.multiline("text", tr("Nachricht bearbeiten"), &item.content)
        } else {
            form = form.note(tr(
                "Eine neue Unterhaltung mit dem Verlauf bis zu dieser Nachricht anlegen.",
            ))
        }
        form.show(move |result| open(text(&result["branchConversation"], "id")));
    }

    pub(super) fn branches(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let id = agent.id.clone();
        load("conversationBranches", json!({"id":id}), move |data| {
            let options = rows(&data, "conversationBranches")
                .iter()
                .enumerate()
                .map(|(i, b)| (format!("{} · {}", i + 1, text(b, "name")), b["id"].clone()));
            Form::new(tr("Zweige"), tr("Öffnen"), "", json!({}))
                .select("id", tr("Unterhaltung"), options, &json!(id))
                .show(move |d| open(text(&d, "id")));
        })
    }

    pub(super) fn jobs(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        load("jobs", json!({"id":agent.id}), move |data| {
            let entries = rows(&data, "jobs");
            if entries.is_empty() {
                inspect(tr("Aufträge"), tr("Keine Aufträge vorhanden."));
                return;
            }
            let opts = entries.iter().map(|j| {
                (
                    format!("{} · {}", text(j, "status"), text(j, "command")),
                    j["id"].clone(),
                )
            });
            Form::new(tr("Aufträge"), "Details", "", json!({}))
                .select("id", tr("Auftrag"), opts, &Value::Null)
                .show(Self::job);
        })
    }

    pub(super) fn job(args: Value) {
        load("job", args, |info| {
            let job = &info["job"];
            let summary = ["command", "output", "error"]
                .iter()
                .map(|k| text(job, k))
                .collect::<Vec<_>>()
                .join("\n");
            if matches!(text(job, "status"), "running" | "pending") {
                Form::new(
                    tr("Auftrag"),
                    tr("Auftrag stoppen"),
                    "stopJob",
                    json!({"id":job["id"]}),
                )
                .note(&summary)
                .save()
            } else {
                inspect(text(job, "status"), &summary)
            }
        });
    }

    pub(super) fn identity(&mut self) {
        load(forms::account::IDENTITY, json!({}), |data| {
            let form = forms::account::identity_form(&data["commitIdentity"])
                .secondary(tr("Git-Verbindungen"), git::settings)
                .secondary("Hugging Face", || huggingface::open(""));
            forms::account::edit_identity(form);
        })
    }
}
