use super::*;
use wasm_bindgen_futures::spawn_local;

struct Command(&'static str, &'static str, fn(&mut Workspace));

impl Workspace {
    fn choices(&self) -> Vec<Command> {
        if self.private.is_some() {
            return vec![Command(
                "/close",
                "Privaten Chat löschen",
                Self::end_private,
            )];
        }
        let Some(agent) = &self.chat.agent else {
            return Vec::new();
        };
        if !self.can_write() || agent.role != "main" || self.replying.is_some() {
            return Vec::new();
        }
        let mut commands = vec![
            Command("/model", "Modell wählen", |w| w.model("main")),
            Command("/thinking", "Denkaufwand einstellen", |w| w.thinking()),
            Command("/approver", "Automatische Prüfung", |w| {
                w.model("approver")
            }),
            Command(
                "/ssh",
                "Öffentlichen SSH-Schlüssel zeigen",
                Self::identity_key,
            ),
            Command("/rename", "Unterhaltung umbenennen", Self::rename),
        ];
        if self.chat.project.is_none() {
            commands.extend([
                Command(
                    "/machine",
                    "Maschine oder Pool wählen",
                    Self::machine_choice,
                ),
                Command("/add-repo", "Git-Quelle hinzufügen", Self::add_repository),
                Command(
                    "/remove-repo",
                    "Git-Quelle entfernen",
                    Self::remove_repository,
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
            "query($id:String!){agent(id:$id){executionTarget} targets:projectTargets(conversation:true){id name kind}}",
            json!({"id":id}),
            move |data| {
                let mut options = vec![("Serverstandard".into(), json!(""))];
                for target in forms::rows(&data, "targets") {
                    let kind = forms::text(target, "kind");
                    let label = if kind == "pool" { "Pool" } else { "Maschine" };
                    options.push((
                        format!("{} · {label}", forms::text(target, "name")),
                        json!(format!("{kind}:{}", forms::text(target, "id"))),
                    ));
                }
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
        let Some(agent) = &self.chat.agent else {
            return;
        };
        Form::new("Git-Quelle hinzufügen","Speichern","mutation($id:String!,$url:String!,$writable:Boolean!){setConversationRepository(id:$id,url:$url,writable:$writable)}",json!({"id":agent.id}))
            .field("url","SSH-Adresse oder öffentliche HTTPS-Adresse","text","")
            .check("writable","Push über SSH erlauben",false)
            .note("Mit /ssh erhältst du den öffentlichen Schlüssel für dieses Repository. Für Git braucht die Unterhaltung eine Ausführungsumgebung.").save();
    }

    fn remove_repository(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let id = agent.id.clone();
        forms::load(
            "query($id:String!){agent(id:$id){repositories{url readOnly}}}",
            json!({"id":id}),
            move |data| {
                let repos = forms::rows(&data["agent"], "repositories");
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
                Form::new("Git-Quelle entfernen","Entfernen","mutation($id:String!,$url:String!){setConversationRepository(id:$id,url:$url,remove:true)}",json!({"id":id}))
                .select("url","Quelle",options,&Value::Null)
                .note("Lokale Dateien bleiben erhalten. Einen hinterlegten öffentlichen Schlüssel kannst du beim Git-Anbieter löschen.").save();
            },
        );
    }

    fn identity_key(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        if !valid_id(&agent.id) {
            return;
        }
        let path = format!("/agent-ssh/{}", agent.id);
        let origin = location();
        spawn_local(async move {
            let result =
                crate::browser::request_json(&path, "application/json", &JsValue::UNDEFINED).await;
            if origin != location() || forms::panel().open() {
                return;
            }
            match result {
                Ok(data) => actions::inspect(
                    "SSH-Schlüssel dieser Unterhaltung",
                    forms::text(&data, "publicKey"),
                ),
                Err(error) => actions::inspect("SSH-Schlüssel", &error),
            }
        })
    }
}
