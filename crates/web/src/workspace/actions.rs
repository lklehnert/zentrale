use super::*;
use forms::{load, rows, text};

pub(super) fn rename(id: &str, name: &str) {
    use crate::browser::label as tr;
    Form::new(
        tr("Unterhaltung umbenennen", "Rename conversation"),
        tr("Speichern", "Save"),
        "mutation($agentId:String!,$name:String!){renameAgent(agentId:$agentId,name:$name)}",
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
    Form::new(title, "Schließen", "", json!({}))
        .note(body)
        .save();
}

impl Workspace {
    pub(super) fn can_write(&self) -> bool {
        !self.chat.archived && matches!(self.chat.permission.as_str(), "owner" | "editor")
    }

    pub(super) fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = div()
            .id("conversation-actions")
            .flex()
            .flex_wrap()
            .gap_2()
            .px_4()
            .py_2()
            .bg(rgb(WHITE))
            .max_h(px(185.))
            .overflow_y_scroll();
        if let Some(agent) = &self.chat.agent {
            bar = bar
                .child(button("Zweige", false, cx, Self::branches))
                .child(button("Aufträge", false, cx, Self::jobs))
                .child(button("Verbrauch", false, cx, Self::usage))
                .child(button("Als HTML exportieren", false, cx, Self::export));
            if !agent.approver_id.is_empty() && agent.role == "main" {
                let id = agent.approver_id.clone();
                bar = bar.child(button("Freigabeprüfungen", false, cx, move |_| open(&id)));
            }
            if agent.role == "approver" && !agent.parent_id.is_empty() {
                let id = agent.parent_id.clone();
                bar = bar.child(button("Zur Unterhaltung", false, cx, move |_| open(&id)));
            }
            if !self.chat.archived
                && agent.role != "approver"
                && (self.chat.permission == "reader" || agent.role != "main")
            {
                bar = bar.child(button("Git-Änderungen", false, cx, Self::review));
            }
            if self.can_write() && agent.role == "main" {
                bar = bar
                    .child(button("Umbenennen", false, cx, Self::rename))
                    .child(button("Modell", false, cx, |this| this.model("main")));
                if agent.project_id.is_empty() {
                    bar = bar.child(button(
                        if agent.chat_pinned {
                            "Loslösen"
                        } else {
                            "Anheften"
                        },
                        false,
                        cx,
                        Self::pin,
                    ));
                } else {
                    bar = bar.child(button("Prüfmodell", false, cx, |this| {
                        this.model("approver")
                    }));
                }
                if let Some(goal) = &self.chat.goal
                    && !matches!(goal.status.as_str(), "cancelled" | "complete")
                    && agent.status != "running"
                {
                    let args = json!({"agentId":agent.id,"goalId":goal.id});
                    let objective = goal.objective.clone();
                    bar=bar.child(button("Ziel abbrechen",false,cx,move|_|{
                        Form::new("Ziel abbrechen?","Ziel abbrechen","mutation($agentId:String!,$goalId:String!){cancelGoal(agentId:$agentId,goalId:$goalId)}",args.clone()).note(&objective).save()
                    }));
                }
                bar = bar.child(button("Löschen", false, cx, Self::remove_conversation));
            }
        }
        if let Some(agent) = &self.chat.agent
            && !agent.project_id.is_empty()
            && !self.chat.archived
            && self.chat.permission == "owner"
        {
            let id = agent.project_id.clone();
            let name = self.chat.workspace_name.clone();
            bar = bar
                .child(button("Teilen", false, cx, Self::share))
                .child(button("Archivieren", false, cx, move |_| {
                    sharing::archive(&id, &name, false)
                }));
        }
        bar.child(button("Bisherige Ansicht", false, cx, |this| {
            this.classic()
        }))
    }

    pub(super) fn rename(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        rename(&agent.id, &agent.name)
    }

    pub(super) fn pin(&mut self) {
        if let Some(agent) = &self.chat.agent {
            self.request(
                "mutation($id:String!,$pinned:Boolean!){setConversationPinned(id:$id,pinned:$pinned)}",
                json!({"id":agent.id,"pinned":!agent.chat_pinned}),
            );
            self.actions = false;
        }
    }

    fn remove_conversation(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let (id, name) = (agent.id.clone(), agent.name.clone());
        load(
            "query($id:String!){agentRemovalBusy(agentId:$id)}",
            json!({"id":id}),
            move |data| {
                let busy = data["agentRemovalBusy"] == true;
                let title = if busy {
                    "Anhalten und löschen?"
                } else {
                    "Unterhaltung löschen?"
                };
                Form::new(title,"Endgültig löschen",r#"mutation($id:String!,$stop:Boolean!){deleteResource(kind:"agent",id:$id,stopRunning:$stop)}"#,json!({"id":id,"stop":busy}))
                .note(&format!("»{name}« und den zugehörigen Verlauf entfernen."))
                .show(move |_| {
                    navigate(&Route::Home.path())
                });
            },
        );
    }

    pub(super) fn branch(&mut self, message: &str, edit: bool) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let Some(item) = self.chat.messages.iter().find(|m| m.id == message) else {
            return;
        };
        let mut form = Form::new(
            "Neuer Zweig",
            if edit {
                "Speichern und senden"
            } else {
                "Abzweigen"
            },
            "mutation($id:String!,$message:String!,$text:String){branchConversation(agentId:$id,messageId:$message,text:$text){id}}",
            json!({"id":agent.id,"message":message}),
        );
        if edit {
            form = form.multiline("text", "Nachricht bearbeiten", &item.content)
        } else {
            form =
                form.note("Eine neue Unterhaltung mit dem Verlauf bis zu dieser Nachricht anlegen.")
        }
        form.show(move |result| open(text(&result["branchConversation"], "id")));
    }

    fn branches(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let id = agent.id.clone();
        load(
            "query($id:String!){conversationBranches(agentId:$id){id name}}",
            json!({"id":id}),
            move |data| {
                let options = rows(&data, "conversationBranches")
                    .iter()
                    .enumerate()
                    .map(|(i, b)| (format!("{} · {}", i + 1, text(b, "name")), b["id"].clone()));
                Form::new("Zweige", "Öffnen", "", json!({}))
                    .select("id", "Unterhaltung", options, &json!(id))
                    .show(move |d| open(text(&d, "id")));
            },
        )
    }

    pub(super) fn jobs(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        load(
            "query($id:String!){jobs(agentId:$id,limit:100){id command status error startedAt}}",
            json!({"id":agent.id}),
            move |data| {
                let entries = rows(&data, "jobs");
                if entries.is_empty() {
                    inspect("Aufträge", "Keine Aufträge vorhanden.");
                    return;
                }
                let opts = entries.iter().map(|j| {
                    (
                        format!("{} · {}", text(j, "status"), text(j, "command")),
                        j["id"].clone(),
                    )
                });
                Form::new("Aufträge", "Details", "", json!({}))
                    .select("id", "Auftrag", opts, &Value::Null)
                    .show(|args| {
                        load(
                            "query($id:String!){job(id:$id){id status command output error}}",
                            args,
                            |info| {
                                let job = &info["job"];
                                let summary = ["command", "output", "error"]
                                    .iter()
                                    .map(|k| text(job, k))
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                if matches!(text(job, "status"), "running" | "pending") {
                                    Form::new(
                                        "Auftrag",
                                        "Auftrag stoppen",
                                        "mutation($id:String!){stopJob(id:$id)}",
                                        json!({"id":job["id"]}),
                                    )
                                    .note(&summary)
                                    .save()
                                } else {
                                    inspect(text(job, "status"), &summary)
                                }
                            },
                        );
                    });
            },
        )
    }

    pub(super) fn identity(&mut self) {
        load(forms::account::IDENTITY, json!({}), |data| {
            let form = forms::account::identity_form(&data["commitIdentity"])
                .secondary("Git-Verbindungen", git::settings)
                .secondary("Hugging Face", || huggingface::open(""));
            forms::account::edit_identity(form);
        })
    }

    pub(super) fn directory(&mut self) {
        load(
            "{conversationDirectory{id name projectName}}",
            json!({}),
            |data| {
                let items = rows(&data, "conversationDirectory");
                if items.is_empty() {
                    inspect("Unterhaltungen", "Keine Unterhaltungen vorhanden.");
                    return;
                }
                let options = items.iter().map(|item| {
                    let project = text(item, "projectName");
                    let name = text(item, "name");
                    let label = if project.is_empty() {
                        name.to_owned()
                    } else {
                        format!("{project} · {name}")
                    };
                    (label, item.clone())
                });
                Form::new("Alle Unterhaltungen", "Öffnen", "", json!({}))
                    .select("agent", "Unterhaltung", options, &Value::Null)
                    .show(|d| open(text(&d["agent"], "id")));
            },
        );
    }
}
