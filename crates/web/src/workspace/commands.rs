use super::*;
use wasm_bindgen_futures::spawn_local;

struct Command(&'static str, &'static str, fn(&mut Workspace));

impl Workspace {
    fn choices(&self) -> Vec<Command> {
        let activity = Command(
            "/activity",
            tr("Werkzeuge und Änderungen"),
            Workspace::activity,
        );
        let mut commands = vec![Command(
            "/appearance",
            tr("Darstellung und Sprache"),
            Self::appearance,
        )];
        let private = self.private.as_ref().map(|p| &p.session);
        let agent = self.chat.agent.as_ref();
        if let Some(session) = private {
            commands.push(Command(
                "/close",
                tr("Privaten Chat löschen"),
                Self::end_private,
            ));
            if session.busy || session.model.is_empty() {
                commands.push(activity);
                return commands;
            }
        } else {
            if self.route == Route::Home {
                commands.push(Command(
                    "/model",
                    tr("Modell wählen"),
                    Self::choose_home_model,
                ));
            }
            if self.has_status() {
                commands.push(Command("/status", tr("Aktueller Stand"), Self::status));
            }
            if self.chat.imported {
                commands.extend([
                    activity,
                    Command("/export", tr("Verlauf als HTML speichern"), Self::export),
                ]);
                if self.chat.import_source().is_some() {
                    commands.push(Command(
                        "continue-import",
                        tr("In neuer Unterhaltung fortsetzen"),
                        Self::continue_import,
                    ));
                }
                return commands;
            }
            if !self.chat.can_write()
                || agent.is_none_or(|a| a.role != "main")
                || self.replying.is_some()
            {
                return commands;
            }
            commands.push(Command("/model", tr("Modell wählen"), |w| w.model("main")));
        }
        commands.extend([
            Command("/thinking", tr("Denkaufwand einstellen"), Self::thinking),
            Command(
                "/ssh",
                tr("Öffentlichen SSH-Schlüssel zeigen"),
                Self::identity_key,
            ),
            activity,
        ]);
        if private.map_or_else(
            || agent.is_some_and(|a| a.project_id.is_empty()),
            |session| session.vm,
        ) {
            if private.is_none() {
                commands.push(Command(
                    "/repo",
                    tr("Git-Quelle durchsuchen"),
                    Self::inspect_repository,
                ));
            }
            commands.extend([
                Command(
                    "/add-repo",
                    tr("Git-Quelle hinzufügen"),
                    Self::add_repository,
                ),
                Command(
                    "/remove-repo",
                    tr("Git-Quelle entfernen"),
                    Self::remove_repository,
                ),
            ]);
        }
        if private.is_some() {
            return commands;
        }
        commands.extend([
            Command("/side", tr("Nebenfrage zum Verlauf"), |w| {
                w.open_side(String::new())
            }),
            Command("/approver", tr("Automatische Prüfung"), |w| {
                w.model("approver")
            }),
            Command("/rename", tr("Unterhaltung umbenennen"), Self::rename),
            Command("/diff", tr("Git-Änderungen prüfen"), Self::review),
            Command("/export", tr("Verlauf als HTML speichern"), Self::export),
            Command("/terminal", tr("VM-Terminal öffnen"), Self::terminal),
            Command(
                "/file",
                tr("Datei im Arbeitsverzeichnis öffnen"),
                Self::workspace_file,
            ),
            Command("/usage", tr("Verbrauch und Diagnose"), Self::usage),
            Command("/jobs", tr("Aufträge"), Self::jobs),
            Command("/new", tr("Neue Unterhaltung mit Modellwahl"), |_| {
                create::open(None)
            }),
        ]);
        if self.account["role"] == "admin" {
            commands.push(Command("/report", tr("Verbrauch aller Konten"), |_| {
                report::open()
            }));
        }
        if agent.is_some_and(|a| !a.project_id.is_empty()) {
            if self.chat.permission == "owner" {
                commands.push(Command("/share", tr("Freigaben verwalten"), Self::share));
            }
            commands.push(Command("/editor", tr("VS Code und Vorschau"), Self::editor));
        }
        if let Some(agent) = agent.filter(|a| a.project_id.is_empty()) {
            commands.extend([
                Command(
                    "/machine",
                    tr("Maschine oder Pool wählen"),
                    Self::machine_choice,
                ),
                Command(
                    "/vpn",
                    tr("Verbindung für diese Unterhaltung"),
                    Self::vpn_policy,
                ),
                Command(
                    "/pin",
                    if agent.chat_pinned {
                        tr("Loslösen")
                    } else {
                        tr("Anheften")
                    },
                    Self::pin,
                ),
            ]);
        }
        commands
    }

    fn quick_actions(&self) -> Vec<Command> {
        let mut options = self.choices();
        if let Some(a) = self.chat.agent.as_ref().filter(|_| self.private.is_none()) {
            options.push(Command("branches", tr("Zweige"), Self::branches));
            if !self.chat.can_write() || self.chat.imported || a.role != "main" {
                options.extend([
                    Command("jobs", tr("Aufträge"), Self::jobs),
                    Command("usage", tr("Verbrauch"), Self::usage),
                ]);
                if !self.chat.imported {
                    options.push(Command("export", tr("Als HTML exportieren"), Self::export));
                }
                if !self.chat.archived && a.role != "approver" {
                    options.push(Command("diff", tr("Git-Änderungen"), Self::review));
                }
            }
            if !a.approver_id.is_empty() && a.role == "main" {
                options.push(Command("review", tr("Freigabeprüfungen"), |w| {
                    w.related_chat(true)
                }));
            }
            if !a.parent_id.is_empty() && a.role == "approver" {
                options.push(Command("parent", tr("Zur Unterhaltung"), |w| {
                    w.related_chat(false)
                }));
            }
            if !a.project_id.is_empty() && !self.chat.archived && self.chat.permission == "owner" {
                options.push(Command("archive", tr("Archivieren"), |w| {
                    if let Some(a) = &w.chat.agent {
                        sharing::archive(&a.project_id, &w.chat.workspace_name, false)
                    }
                }));
            }
            if self.chat.can_write() && a.role == "main" {
                options.push(Command("delete", tr("Löschen"), Self::remove_conversation));
            }
        }
        options.push(Command("new-chat", tr("Neue Unterhaltung"), Self::new_chat));
        if self.private.is_none() {
            options.push(Command("private", tr("Privater Chat"), Self::start_private));
        }
        options
    }

    fn related_chat(&mut self, reviewer: bool) {
        if let Some(a) = &self.chat.agent {
            let id = if reviewer {
                &a.approver_id
            } else {
                &a.parent_id
            };
            if valid_id(id) {
                self.select_chat(&Route::Chat(id.clone()).path())
            }
        }
    }

    pub(super) fn directory(&mut self) {
        self.palette(true);
    }

    pub(super) fn conversation_actions(&mut self) {
        self.palette(false);
    }

    fn palette(&self, include_chats: bool) {
        let actions: Vec<_> = self
            .quick_actions()
            .into_iter()
            .filter(|command| {
                include_chats
                    || !matches!(
                        command.0,
                        "private" | "new-chat" | "/appearance" | "/new" | "/report"
                    )
            })
            .map(|Command(id, label, _)| json!({"id":id,"label":label}))
            .collect();
        let notify = self.web.notify.clone().unwrap();
        palette::open(json!({"commands":actions}), include_chats, move |key| {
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
            self.settings_open = false;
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
                    control(key, cx, move |this| this.execute(run))
                        .ghost()
                        .w_full()
                        .h(px(38.))
                        .justify_start()
                        .accessibility_label(label)
                        .child(div().w(px(110.)).text_color(color(ACCENT)).child(key))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(label),
                        ),
                );
            }
        }
        menu
    }

    pub(super) fn run_command(&mut self) -> bool {
        let (owner, draft) = self.web.draft();
        if let Some(question) = crate::composer::side_question(&draft)
            && self.private.is_none()
            && self.replying.is_none()
            && self
                .chat
                .agent
                .as_ref()
                .is_some_and(|a| a.id == owner && a.role == "main")
            && self.chat.can_write()
        {
            let owner = owner.to_owned();
            self.web.clear(&owner, &draft);
            self.command.clear();
            self.open_side(question.to_owned());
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
            self.error = Some(tr("Befehl auswählen oder eine Nachricht schreiben.").into());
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
        run(self);
    }

    fn vpn_policy(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let form = Form::new(
            tr("Verbindung"),
            tr("Speichern"),
            "setConversationVPN",
            json!({"id":agent.id}),
        );
        ui::network_select(form,self.current_network()).note(tr("VPN und Tor schützen die Verbindung zum Modell. Git und entfernte Maschinen stehen dabei nicht zur Verfügung.")).save();
    }

    fn machine_choice(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let id = agent.id.clone();
        forms::load("placement", json!({"id":id}), move |data| {
            let current = &data["agent"];
            let mut options = vec![(tr("Zentrale-Server").into(), json!(""))];
            let vpn = current["requireVpn"] == true;
            if !vpn {
                options.extend(settings::targets(&data));
            }
            let mut form = Form::new(
                tr("Ausführungsort"),
                tr("Speichern"),
                "setConversationTarget",
                json!({"id":id}),
            );
            if options.len() == 1 {
                form = form.note(if vpn {
                    tr("Mit VPN oder Tor läuft Goose auf dem Zentrale-Server.")
                } else {
                    tr("Für dein Konto ist keine weitere Maschine verfügbar.")
                });
            }
            let form = form.select(
                "target",
                tr("Maschine oder Pool"),
                options,
                &current["preferredTarget"],
            );
            form.control::<web_sys::HtmlSelectElement>("target")
                .set_id("agent-target");
            let form = form.check(
                "remoteGoose",
                tr("Goose auf dieser Maschine ausführen"),
                current["remoteGoose"] == true
                    || forms::text(current, "preferredTarget").is_empty(),
            );
            form.control::<web_sys::HtmlInputElement>("remoteGoose")
                .set_id("remote-agent");
            forms::append(&form.controls, "p", "").set_id("agent-target-note");
            let update = || {
                let remote = forms::element("agent-target")
                    .unchecked_into::<web_sys::HtmlSelectElement>()
                    .selected_index()
                    > 0;
                let toggle =
                    forms::element("remote-agent").unchecked_into::<web_sys::HtmlInputElement>();
                let note = forms::element("agent-target-note");
                toggle.set_disabled(!remote);
                toggle
                    .parent_element()
                    .unwrap()
                    .unchecked_into::<web_sys::HtmlElement>()
                    .set_hidden(!remote);
                note.set_text_content(Some(if !remote {""} else if toggle.checked() {
                    tr("Die Maschine erhält die aktuelle Nachricht, Werkzeugaufrufe und Antworten. Bei Git-Abfragen erhält sie auch den Dateistand. Zugangsschlüssel bleiben auf dem Server.")
                } else {
                    tr("Nur Git-Abfragen laufen auf der Maschine. Sie erhält dafür den aktuellen Dateistand.")
                }));
            };
            update();
            let change = Closure::<dyn Fn()>::new(update).into_js_value();
            for field in ["target", "remoteGoose"] {
                form.control::<web_sys::HtmlElement>(field)
                    .set_onchange(Some(change.unchecked_ref()));
            }
            form.save();
        });
    }

    fn identity_key(&mut self) {
        if let Some(chat) = &self.private {
            chat.control()(json!({"type":"ssh"}));
            return;
        }
        let Some(agent) = &self.chat.agent else {
            return;
        };
        if valid_id(&agent.id) {
            regular_keys(agent.id.clone(), false)
        }
    }
}

fn regular_keys(id: String, compatible: bool) {
    let scope = forms::generation();
    let _ = forms::panel().set_attribute("data-loading", "");
    let origin = location();
    spawn_local(async move {
        let result =
            crate::browser::post("conversationKeys", json!({"id":id,"compatible":compatible}))
                .await
                .map(|mut v| v["conversationKeys"].take());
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
                        regular_keys(id.clone(), true)
                    }
                },
            ),
            Err(error) => Form::new(
                tr("SSH-Schlüssel"),
                crate::appearance::variant("Erneut versuchen", "Retry"),
                "",
                json!({}),
            )
            .error(&error)
            .show(move |_| regular_keys(id.clone(), false)),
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
        tr("SSH-Schlüssel dieser Unterhaltung"),
        if offer {
            tr("Fertig")
        } else {
            tr("Schließen")
        },
        "",
        json!({}),
    )
    .note(tr(
        "Hinterlege den öffentlichen Schlüssel in authorized_keys des Zielkontos.",
    ))
    .readonly(tr("Öffentlicher Schlüssel · ML-DSA-44 / Ed25519"), primary);
    forms::copy(
        &form.controls,
        tr("Öffentlichen Schlüssel kopieren"),
        primary,
    );
    if private {
        form=form.note(tr("Die privaten Schlüssel verfallen beim Schließen des Chats. Entferne den Eintrag danach beim Git-Anbieter."))
    }
    if offer {
        form = form.check(
            "compatible",
            tr("Zusätzlich einen ECDSA-Schlüssel für ältere Server erzeugen"),
            false,
        );
    } else if !compatible.is_empty() {
        form = form.readonly(tr("Kompatibilitätsschlüssel · ECDSA P-521"), compatible);
        forms::copy(
            &form.controls,
            tr("Kompatibilitätsschlüssel kopieren"),
            compatible,
        );
    }
    form.show(move |args| {
        if args["compatible"] == true {
            generate()
        }
    });
}
