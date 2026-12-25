use super::*;
use wasm_bindgen_futures::spawn_local;

struct Command(&'static str, &'static str, fn(&mut Workspace));

const ACTIVITY: Command = Command("/activity", "Werkzeuge und Änderungen", Workspace::activity);

impl Workspace {
    fn choices(&self) -> Vec<Command> {
        let mut commands = vec![Command(
            "/appearance",
            crate::browser::label("Darstellung und Sprache", "Appearance and language"),
            Self::appearance,
        )];
        let private = self.private.as_ref().map(|p| &p.session);
        let agent = self.chat.agent.as_ref();
        if let Some(session) = private {
            commands.push(Command(
                "/close",
                "Privaten Chat löschen",
                Self::end_private,
            ));
            if session.busy || session.model.is_empty() {
                commands.push(ACTIVITY);
                return commands;
            }
        } else {
            if !self.can_write()
                || agent.is_none_or(|a| a.role != "main")
                || self.replying.is_some()
            {
                return commands;
            }
            commands.push(Command("/model", "Modell wählen", |w| w.model("main")));
        }
        commands.extend([
            Command("/thinking", "Denkaufwand einstellen", Self::thinking),
            Command(
                "/ssh",
                "Öffentlichen SSH-Schlüssel zeigen",
                Self::identity_key,
            ),
            ACTIVITY,
        ]);
        if private.map_or_else(
            || agent.is_some_and(|a| a.project_id.is_empty()),
            |session| session.vm,
        ) {
            commands.extend([
                Command("/add-repo", "Git-Quelle hinzufügen", Self::add_repository),
                Command(
                    "/remove-repo",
                    "Git-Quelle entfernen",
                    Self::remove_repository,
                ),
            ]);
        }
        if private.is_some() {
            return commands;
        }
        commands.extend([
            Command("/side", "Nebenfrage zum Verlauf", |w| {
                w.open_side(String::new())
            }),
            Command("/approver", "Automatische Prüfung", |w| {
                w.model("approver")
            }),
            Command("/rename", "Unterhaltung umbenennen", Self::rename),
            Command("/diff", "Git-Änderungen prüfen", Self::review),
            Command("/export", "Verlauf als HTML speichern", Self::export),
            Command("/terminal", "VM-Terminal öffnen", Self::terminal),
            Command(
                "/file",
                "Datei im Arbeitsverzeichnis öffnen",
                Self::workspace_file,
            ),
            Command("/usage", "Verbrauch und Diagnose", Self::usage),
            Command("/jobs", "Aufträge", Self::jobs),
            Command("/new", "Neue Unterhaltung mit Kontext", |w| {
                create::open(json!(w.chat.agent.as_ref().map(|a| &a.project_id)), false)
            }),
        ]);
        if self.account["role"] == "admin" {
            commands.push(Command("/report", "Verbrauch aller Konten", |_| {
                report::open()
            }));
        }
        if agent.is_some_and(|a| !a.project_id.is_empty()) {
            if self.chat.permission == "owner" {
                commands.push(Command("/share", "Freigaben verwalten", Self::share));
            }
            commands.push(Command("/editor", "VS Code und Vorschau", Self::editor));
        }
        if let Some(agent) = agent.filter(|a| a.project_id.is_empty()) {
            commands.extend([
                Command(
                    "/machine",
                    "Maschine oder Pool wählen",
                    Self::machine_choice,
                ),
                Command("/vpn", "VPN für diese Unterhaltung", Self::vpn_policy),
                Command(
                    "/pin",
                    if agent.chat_pinned {
                        "Loslösen"
                    } else {
                        "Anheften"
                    },
                    Self::pin,
                ),
            ]);
        }
        commands
    }

    fn quick_actions(&self) -> Vec<Command> {
        let mut options = self.choices();
        options.push(Command("new-chat", "Neue Unterhaltung", Self::new_chat));
        if self.private.is_none() {
            options.push(Command("private", "Privater Chat", Self::start_private));
        }
        options
    }

    pub(super) fn directory(&mut self) {
        let actions: Vec<_> = self
            .quick_actions()
            .into_iter()
            .map(|Command(id, label, _)| json!({"id":id,"label":label}))
            .collect();
        let notify = self.web.notify.clone().unwrap();
        palette::open(json!({"commands":actions}), false, move |key| {
            notify(Event::QuickAction(key))
        });
    }

    pub(super) fn quick_action(&mut self, key: &str) {
        if key.starts_with("#/") {
            self.select_chat(key);
            return;
        }
        // Re-evaluate the live permissions. Unlike slash completion, a
        // shortcut must not clear an unrelated draft.
        if let Some(Command(_, _, run)) = self.quick_actions().into_iter().find(|c| c.0 == key) {
            self.menu = false;
            self.actions = false;
            self.error = None;
            run(self)
        }
    }

    pub(super) fn commands(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut menu = div()
            .id("commands")
            .max_h(px(198.))
            .mx_4()
            .overflow_y_scroll()
            .bg(color(SURFACE))
            .flex_shrink_0()
            .rounded_md();
        for Command(key, label, run) in self.choices() {
            if key.starts_with(&self.command) {
                menu = menu.child(
                    div()
                        .id(key)
                        .flex()
                        .gap_3()
                        .py_2()
                        .px_3()
                        .cursor_pointer()
                        .hover(|style| style.bg(color(TINT)))
                        .child(div().w(px(110.)).text_color(color(TEAL)).child(key))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.execute(run);
                            cx.notify()
                        })),
                );
            }
        }
        menu
    }

    pub(super) fn run_command(&mut self) -> bool {
        let (owner, draft) = self.web.draft();
        if let Some(question) = draft
            .strip_prefix("/side")
            .filter(|q| q.is_empty() || q.starts_with(char::is_whitespace))
            && self.private.is_none()
            && self.replying.is_none()
            && self
                .chat
                .agent
                .as_ref()
                .is_some_and(|a| a.id == owner && a.role == "main")
            && self.can_write()
        {
            let owner = owner.to_owned();
            self.web.clear(&owner, &draft);
            self.command.clear();
            self.open_side(question.trim().to_owned());
            return true;
        }
        if self.command.is_empty() {
            return false;
        }
        if self.command != draft {
            self.command.clear();
            return false;
        }
        let choices = self.choices();
        let Some(Command(_, _, run)) = choices.iter().find(|c| c.0 == draft) else {
            self.error = Some("Befehl auswählen oder eine Nachricht schreiben.".into());
            return true;
        };
        self.execute(*run);
        true
    }

    fn execute(&mut self, run: fn(&mut Workspace)) {
        let (owner, text) = self.web.draft();
        if text != self.command {
            return;
        }
        let target = owner.to_owned();
        self.web.clear(&target, &text);
        self.command.clear();
        self.error = None;
        self.actions = false;
        run(self);
    }

    fn vpn_policy(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        Form::new("Verbindung","Speichern","mutation($id:String!,$required:Boolean!){setConversationVPN(id:$id,required:$required)}",json!({"id":agent.id}))
            .check("required","Nur mit VPN antworten",agent.require_vpn)
            .note("Ohne aktiven Tunnel wartet die Unterhaltung. Die Netzwerkeinstellungen des Servers und externer Maschinen bleiben unverändert.").save();
    }

    fn machine_choice(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let id = agent.id.clone();
        forms::load(
            "query($id:String!){agent(id:$id){executionTarget} targets:conversationTargets{id name kind}}",
            json!({"id":id}),
            move |data| {
                let mut options = vec![("Serverstandard".into(), json!(""))];
                options.extend(settings::targets(&data));
                let mut form = Form::new(
                    "Ausführungsort",
                    "Speichern",
                    "mutation($id:String!,$target:String!){setConversationTarget(id:$id,target:$target)}",
                    json!({"id":id}),
                );
                if options.len() == 1 {
                    form = form.note("Für dein Konto ist keine weitere Maschine verfügbar.");
                }
                form.select("target","Code ausführen auf",options,&data["agent"]["executionTarget"])
                .note("Jede Auswahl hat ein eigenes Arbeitsverzeichnis. Beim Wechsel bleiben Dateien am bisherigen Ort.").save();
            },
        );
    }

    fn identity_key(&mut self) {
        if let Some(chat) = &self.private {
            chat.control()(json!({"type":"ssh"}));
            return;
        }
        let Some(agent) = &self.chat.agent else {
            return;
        };
        agent_keys(&agent.id);
    }
}

pub(super) fn agent_keys(id: &str) {
    if valid_id(id) {
        regular_keys(format!("/agent-ssh/{id}"), false)
    }
}

fn regular_keys(path: String, compatible: bool) {
    let scope = forms::generation();
    let _ = forms::panel().set_attribute("data-loading", "");
    let origin = location();
    spawn_local(async move {
        let body = if compatible {
            JsValue::from_str(r#"{"action":"compatible"}"#)
        } else {
            JsValue::UNDEFINED
        };
        let result = crate::browser::request_json(&path, "application/json", &body).await;
        if scope != forms::generation() || origin != location() || forms::panel().open() {
            return;
        }
        let _ = forms::panel().remove_attribute("data-loading");
        match result {
            Ok(data) => show_keys(
                forms::text(&data, "publicKey"),
                forms::text(&data, "compatiblePublicKey"),
                false,
                data["canEdit"] == true,
                move || {
                    if origin == location() {
                        regular_keys(path.clone(), true)
                    }
                },
            ),
            Err(error) => Form::new(
                crate::browser::label("SSH-Schlüssel", "SSH key"),
                crate::browser::label("Erneut versuchen", "Retry"),
                "",
                json!({}),
            )
            .error(&error)
            .show(move |_| regular_keys(path.clone(), false)),
        }
    })
}

pub(super) fn show_keys(
    primary: &str,
    compatible: &str,
    private: bool,
    can_edit: bool,
    generate: impl Fn() + 'static,
) {
    use crate::browser::label as tr;
    let offer = can_edit && compatible.is_empty();
    let mut form = Form::new(
        tr("SSH-Schlüssel dieser Unterhaltung", "Conversation SSH keys"),
        if offer {
            tr("Fertig", "Done")
        } else {
            tr("Schließen", "Close")
        },
        "",
        json!({}),
    )
    .note(tr(
        "Hinterlege den öffentlichen Schlüssel in authorized_keys des Zielkontos.",
        "Add the public key to the target account's authorized_keys file.",
    ))
    .readonly(
        tr(
            "Öffentlicher Schlüssel · ML-DSA-44 / Ed25519",
            "Public key · ML-DSA-44 / Ed25519",
        ),
        primary,
    );
    forms::copy(
        &form.controls,
        tr("Öffentlichen Schlüssel kopieren", "Copy public key"),
        primary,
    );
    if private {
        form=form.note(tr("Die privaten Schlüssel verfallen beim Schließen des Chats. Entferne den Eintrag danach beim Git-Anbieter.","The private keys expire when the chat closes. Remove the entry from the Git provider afterwards."))
    }
    if offer {
        form = form.check(
            "compatible",
            tr(
                "Zusätzlich einen ECDSA-Schlüssel für ältere Server erzeugen",
                "Generate an additional ECDSA key for older servers",
            ),
            false,
        );
    } else if !compatible.is_empty() {
        form = form.readonly(
            tr(
                "Kompatibilitätsschlüssel · ECDSA P-521",
                "Compatibility key · ECDSA P-521",
            ),
            compatible,
        );
        forms::copy(
            &form.controls,
            tr(
                "Kompatibilitätsschlüssel kopieren",
                "Copy compatibility key",
            ),
            compatible,
        );
    }
    form.show(move |args| {
        if args["compatible"] == true {
            generate()
        }
    });
}
