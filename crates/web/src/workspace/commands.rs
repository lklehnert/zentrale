use super::*;
use wasm_bindgen_futures::spawn_local;

struct Command(&'static str, &'static str, fn(&mut Workspace));

const ACTIVITY: Command = Command("/activity", "Werkzeuge und Änderungen", Workspace::activity);

impl Workspace {
    fn choices(&self) -> Vec<Command> {
        let mut commands = Vec::new();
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
            Command("/approver", "Automatische Prüfung", |w| {
                w.model("approver")
            }),
            Command("/rename", "Unterhaltung umbenennen", Self::rename),
            Command("/diff", "Git-Änderungen prüfen", Self::review),
            Command("/export", "Verlauf als HTML speichern", Self::export),
            Command("/usage", "Verbrauch und Diagnose", Self::usage),
            Command("/jobs", "Aufträge", Self::jobs),
        ]);
        if agent.is_some_and(|a| !a.project_id.is_empty()) {
            commands.push(Command("/editor", "VS Code und Vorschau", Self::editor));
            commands.push(Command("/terminal", "VM-Terminal öffnen", Self::terminal));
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

    pub(super) fn commands(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut menu = div()
            .id("commands")
            .max_h(px(198.))
            .mx_4()
            .overflow_y_scroll()
            .bg(rgb(WHITE))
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
                        .hover(|style| style.bg(rgb(TINT)))
                        .child(div().w(px(110.)).text_color(rgb(TEAL)).child(key))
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
        if self.command.is_empty() {
            return false;
        }
        let (_, draft) = self.web.draft();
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

    fn add_repository(&mut self) {
        if let Some(chat) = &self.private {
            edit_repository(None, Some(chat.control()), None);
        } else if let Some(agent) = &self.chat.agent {
            edit_repository(Some(&agent.id), None, None);
        }
    }

    fn remove_repository(&mut self) {
        if let Some(chat) = &self.private {
            let sources = chat
                .session
                .repositories
                .as_array()
                .map_or(&[][..], Vec::as_slice);
            edit_repository(None, Some(chat.control()), Some(sources));
        } else if let Some(agent) = &self.chat.agent {
            let id = agent.id.clone();
            forms::load(
                "query($id:String!){agent(id:$id){repositories{url readOnly}}}",
                json!({"id":id}),
                move |data| {
                    edit_repository(
                        Some(&id),
                        None,
                        Some(forms::rows(&data["agent"], "repositories")),
                    );
                },
            );
        }
    }

    fn identity_key(&mut self) {
        if let Some(chat) = &self.private {
            chat.control()(json!({"type":"ssh"}));
            return;
        }
        let Some(agent) = &self.chat.agent else {
            return;
        };
        if !valid_id(&agent.id) {
            return;
        }
        regular_keys(format!("/agent-ssh/{}", agent.id), false);
    }
}

fn regular_keys(path: String, compatible: bool) {
    let origin = location();
    spawn_local(async move {
        let body = if compatible {
            JsValue::from_str(r#"{"action":"compatible"}"#)
        } else {
            JsValue::UNDEFINED
        };
        let result = crate::browser::request_json(&path, "application/json", &body).await;
        if origin != location() || forms::panel().open() {
            return;
        }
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
            Err(error) => actions::inspect("SSH-Schlüssel", &error),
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
    let offer = can_edit && compatible.is_empty();
    let mut form = Form::new(
        "SSH-Schlüssel dieser Unterhaltung",
        if offer { "Fertig" } else { "Schließen" },
        "",
        json!({}),
    )
    .readonly("Öffentlicher Schlüssel", primary);
    if private {
        form=form.note("Die privaten Schlüssel verfallen beim Schließen des Chats. Entferne den Eintrag danach beim Git-Anbieter.")
    }
    if offer {
        form = form.check(
            "compatible",
            "Zusätzlich einen ECDSA-Schlüssel für ältere Server erzeugen",
            false,
        );
    } else if !compatible.is_empty() {
        form = form.readonly("Kompatibler Schlüssel (ECDSA)", compatible);
    }
    form.show(move |args| {
        if args["compatible"] == true {
            generate()
        }
    });
}

fn edit_repository(id: Option<&str>, send: Option<Rc<dyn Fn(Value)>>, sources: Option<&[Value]>) {
    const SAVE: &str = "mutation($id:String!,$url:String!,$remove:Boolean!,$writable:Boolean!){
        setConversationRepository(id:$id,url:$url,remove:$remove,writable:$writable)}";
    let query = if send.is_some() { "" } else { SAVE };
    let args = json!({"id":id,"remove":sources.is_some(),"writable":false});
    let form = if let Some(repos) = sources {
        if repos.is_empty() {
            actions::inspect("Git-Quellen", "Diese Unterhaltung hat keine Git-Quellen.");
            return;
        }
        let options = repos.iter().map(|repo| {
            let mode = if repo["readOnly"] == true {
                "Lesen"
            } else {
                "Lesen und Schreiben"
            };
            (
                format!("{} · {mode}", forms::text(repo, "url")),
                repo["url"].clone(),
            )
        });
        Form::new("Git-Quelle entfernen","Entfernen",query,args)
            .select("url","Quelle",options,&Value::Null)
            .note("Lokale Dateien bleiben erhalten. Einen hinterlegten öffentlichen Schlüssel kannst du beim Git-Anbieter löschen.")
    } else {
        Form::new("Git-Quelle hinzufügen","Speichern",query,args)
            .field("url","SSH-Adresse oder öffentliche HTTPS-Adresse","text","")
            .check("writable","Push über SSH erlauben",false)
            .note("Mit /ssh erhältst du den öffentlichen Schlüssel für dieses Repository. Für Git braucht die Unterhaltung eine Ausführungsumgebung.")
    };
    form.show(move|data|if let Some(send)=&send{
        send(json!({"type":"repository","text":data["url"],"remove":data["remove"],"writable":data["writable"]}));
    });
}
