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

    fn identity_key(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        if !valid_id(&agent.id) {
            return;
        }
        let path = format!("/agent-ssh/{}", agent.id);
        spawn_local(async move {
            let result =
                crate::browser::request_json(&path, "application/json", &JsValue::UNDEFINED).await;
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
