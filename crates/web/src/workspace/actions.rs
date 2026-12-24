use super::*;
use forms::{load, rows, text};

fn open(project: &str, id: &str) {
    if !valid_id(id) {
        return;
    }
    let next = if project.is_empty() {
        Route::Chat(id.into())
    } else {
        Route::Project(project.into(), id.into())
    };
    navigate(&next.path());
}

pub(super) fn inspect(title: &str, body: &str) {
    Form::new(title, "Schließen", "", json!({}))
        .note(body)
        .save();
}

impl Workspace {
    fn project_id(&self) -> String {
        self.chat
            .project
            .as_ref()
            .map(|p| p.id.clone())
            .unwrap_or_default()
    }

    pub(super) fn can_write(&self) -> bool {
        self.chat.project.as_ref().is_none_or(|p| {
            !p.archived
                && !p
                    .read_only_member_ids
                    .iter()
                    .any(|id| self.account["id"] == *id)
        })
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
                .child(button("Aufträge", false, cx, Self::jobs));
            if self.can_write() && agent.role == "main" {
                bar = bar
                    .child(button("Umbenennen", false, cx, Self::rename))
                    .child(button("Modell", false, cx, |this| this.model("main")));
                if self.chat.project.is_none() {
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
        if let Some(project) = &self.chat.project
            && !project.archived
            && (self.account["id"] == project.owner_id
                || (project.owner_id.is_empty() && self.account["id"] == "initial-admin"))
        {
            let args = json!({"id":project.id});
            let note = format!(
                "»{}« archivieren und die Arbeitsumgebung freigeben? Der Verlauf bleibt lesbar.",
                project.name
            );
            bar = bar
                .child(button("Teilen", false, cx, Self::share))
                .child(button("Archivieren", false, cx, move |_| {
                    Form::new(
                        "Projekt archivieren?",
                        "Archivieren",
                        "mutation($id:String!){archiveProject(projectId:$id)}",
                        args.clone(),
                    )
                    .note(&note)
                    .save()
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
        Form::new(
            "Unterhaltung umbenennen",
            "Speichern",
            "mutation($id:String!,$name:String!){renameAgent(agentId:$id,name:$name)}",
            json!({"id":agent.id}),
        )
        .field("name", "Name", "text", &agent.name)
        .save()
    }

    pub(super) fn pin(&mut self) {
        if let Some(agent) = &self.chat.agent {
            self.request(
                "mutation($id:String!,$pinned:Boolean!){setShortChatPinned(id:$id,pinned:$pinned)}",
                json!({"id":agent.id,"pinned":!agent.chat_pinned}),
            );
            self.actions = false;
        }
    }

    fn remove_conversation(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let (id, name, project) = (agent.id.clone(), agent.name.clone(), self.project_id());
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
                    let next=if project.is_empty(){Route::Home}else{Route::Project(project.clone(),String::new())};
                    navigate(&next.path())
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
        let project = self.project_id();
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
        form.show(move |result| open(&project, text(&result["branchConversation"], "id")));
    }

    fn branches(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let (id, project) = (agent.id.clone(), self.project_id());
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
                    .show(move |d| open(&project, text(&d, "id")));
            },
        )
    }

    fn jobs(&mut self) {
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
        load("{commitIdentity{name email}}", json!({}), |data| {
            Form::new(
                "Git-Identität",
                "Speichern",
                "mutation($identity:CommitIdentityInput!){setCommitIdentity(input:$identity)}",
                json!({}),
            )
            .identity(&data["commitIdentity"])
            .save()
        })
    }

    pub(super) fn directory(&mut self) {
        load(
            "{conversationDirectory{id name projectId projectName}}",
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
                    .show(|d| open(text(&d["agent"], "projectId"), text(&d["agent"], "id")));
            },
        );
    }

    pub(super) fn details(&self, id: &str) {
        let chat = self
            .private
            .as_ref()
            .map_or(&self.chat, |p| &p.session.chat);
        let Some(item) = chat.messages.iter().find(|m| m.id == id) else {
            return;
        };
        let mut parts = vec![item.content.as_str()];
        for action in &item.activities {
            for field in ["name", "arguments", "justification", "content"] {
                let value = text(action, field);
                if !value.is_empty() {
                    parts.push(value)
                }
            }
        }
        for change in item
            .changes
            .iter()
            .chain(item.change.iter().filter(|_| item.changes.is_empty()))
        {
            for field in ["path", "patch", "notice"] {
                parts.push(text(change, field))
            }
        }
        inspect(
            item.tool_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("Details"),
            &parts.join("\n\n"),
        );
    }
}
