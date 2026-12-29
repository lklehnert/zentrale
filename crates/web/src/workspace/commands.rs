use super::*;
use gpui_kit::{
    Anchor,
    component::{
        button::Button,
        menu::{DropdownMenu as _, PopupMenuItem},
    },
};
use wasm_bindgen_futures::spawn_local;

#[derive(Clone, Copy)]
struct Command(&'static str, &'static str, fn(&mut Workspace));

impl Command {
    fn needs_native_chat(self) -> bool {
        matches!(
            self.0,
            "/model"
                | "/thinking"
                | "/vpn"
                | "/tor"
                | "/machine"
                | "/ssh"
                | "/terminal"
                | "/repos"
                | "/attach-repo"
                | "/detach-repo"
                | "/approver"
                | "/side"
        )
    }
}

fn network_commands() -> [Command; 2] {
    [
        Command("/vpn", tr("VPN umschalten"), |w| {
            w.set_network(Network::Vpn, true)
        }),
        Command("/tor", tr("Tor umschalten"), |w| {
            w.set_network(Network::Tor, true)
        }),
    ]
}

#[derive(Default)]
pub(super) struct SlashMenu {
    prefix: String,
    selected: Option<&'static str>,
    scroll: ScrollHandle,
}

impl SlashMenu {
    pub(super) fn set(&mut self, prefix: &str) {
        if self.prefix != prefix {
            self.prefix = prefix.into();
            self.selected = None;
            self.scroll.scroll_to_item(0);
        }
    }

    pub(super) fn clear(&mut self) {
        self.set("");
    }

    fn index(&self, choices: &[Command]) -> usize {
        self.selected
            .and_then(|key| choices.iter().position(|choice| choice.0 == key))
            .unwrap_or_default()
    }
}

pub(super) fn announce_selection(selection: Option<String>) {
    let element = crate::browser::window()
        .document()
        .and_then(|doc| doc.get_element_by_id("command-selection"));
    if let Some(element) = element
        && element.text_content().as_deref().unwrap_or("") != selection.as_deref().unwrap_or("")
    {
        element.set_text_content(selection.as_deref());
    }
}

impl Workspace {
    fn choices(&self) -> Vec<Command> {
        let mut commands = Vec::new();
        let private = self.private.as_ref().map(|p| &p.session);
        let agent = self.chat.agent.as_ref();
        let continuing = self.chat.can_continue();
        if let Some(session) = private {
            commands.push(Command(
                "privacy",
                tr("Datenschutz dieses Chats"),
                Self::private_details,
            ));
            commands.push(Command(
                "/close",
                tr("Privaten Chat löschen"),
                Self::end_private,
            ));
            if session.busy || session.model.is_empty() {
                return commands;
            }
            commands.push(Command(
                "/web",
                tr("Webzugriff einstellen"),
                Self::private_search,
            ));
        } else {
            if self.route == Route::Home || self.private_draft.is_some() {
                commands.push(Command(
                    "/model",
                    tr("Modell wählen"),
                    Self::choose_home_model,
                ));
                commands.extend(network_commands());
                commands.push(Command(
                    "/thinking",
                    tr("Denkaufwand einstellen"),
                    Self::thinking,
                ));
                commands.push(Command(
                    "/machine",
                    tr("Maschine oder Pool wählen"),
                    Self::machine_choice,
                ));
                if self.private_draft.is_some() {
                    commands.push(Command(
                        "/close",
                        tr("Privaten Chat löschen"),
                        Self::discard_private_draft,
                    ));
                    return commands;
                }
                commands.push(Command("/side", tr("Nebenfrage zum Verlauf"), |w| {
                    w.open_side(String::new())
                }));
            }
            if self.route != Route::Home
                && self.chat.can_edit_metadata()
                && let Some(agent) = agent
            {
                commands.extend([
                    Command("/rename", tr("Unterhaltung umbenennen"), Self::rename),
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
            if self.chat.imported && !continuing {
                commands.push(Command(
                    "/export",
                    tr("Verlauf als HTML speichern"),
                    Self::export,
                ));
                return commands;
            }
            if !(self.chat.can_write() || continuing)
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
        ]);
        if private.is_none() && (continuing || agent.is_some_and(|a| a.project_id.is_empty())) {
            commands.extend([
                Command(
                    "/repos",
                    tr("Git-Quellen anzeigen"),
                    Self::show_repositories,
                ),
                Command(
                    "/attach-repo",
                    tr("Git-Quelle verbinden"),
                    Self::attach_repository,
                ),
                Command(
                    "/detach-repo",
                    tr("Git-Quelle trennen"),
                    Self::detach_repository,
                ),
            ]);
        }
        if let Some(session) = private {
            if session.vm && !session.busy {
                commands.extend([
                    Command("/terminal", tr("VM-Terminal öffnen"), Self::terminal),
                    Command(
                        "/machine",
                        tr("Maschine oder Pool wählen"),
                        Self::machine_choice,
                    ),
                ]);
            }
            return commands;
        }
        if self.can_open_side() || continuing {
            commands.push(Command("/side", tr("Nebenfrage zum Verlauf"), |w| {
                w.open_side(String::new())
            }));
        }
        commands.extend([
            Command("/approver", tr("Automatische Prüfung"), |w| {
                w.model("approver")
            }),
            Command("/export", tr("Verlauf als HTML speichern"), Self::export),
            Command("/terminal", tr("VM-Terminal öffnen"), Self::terminal),
            Command("/usage", tr("Verbrauch und Diagnose"), Self::usage),
            Command("/new", tr("Neue Unterhaltung"), Self::new_chat),
        ]);
        if agent.is_some_and(|a| !a.project_id.is_empty()) && self.chat.permission == "owner" {
            commands.push(Command("/share", tr("Freigaben verwalten"), Self::share));
        }
        if continuing || agent.is_some_and(|a| a.project_id.is_empty()) {
            commands.extend(network_commands());
            commands.push(Command(
                "/machine",
                tr("Maschine oder Pool wählen"),
                Self::machine_choice,
            ));
        }
        commands
    }

    pub(super) fn terminal(&mut self) {
        if let Some(chat) = &self.private {
            chat.terminal();
            return;
        }
        if let Some(agent) = self.chat.agent.as_ref()
            && self.chat.can_write()
            && valid_id(&agent.id)
        {
            crate::terminal::open(&agent.id);
        }
    }

    fn private_search(&mut self) {
        if let Some(chat) = &self.private {
            let send = chat.control();
            Form::new(tr("Webzugriff"), tr("Übernehmen"), "", json!({}))
                .note(tr(
                    "Suchbegriffe gehen an den Suchdienst. Webseiten werden über die Verbindung dieses Chats abgerufen.",
                ))
                .select(
                    "enabled",
                    tr("Websuche und Seitenabruf erlauben"),
                    [
                        (tr("Deaktiviert").into(), json!(false)),
                        (tr("Aktiviert").into(), json!(true)),
                    ],
                    &json!(chat.session.search == "on"),
                )
                .show(move |args| send(json!({"type":"search","enabled":args["enabled"] == true})));
        }
    }

    fn quick_actions(&self) -> Vec<Command> {
        let mut options = self.choices();
        options.push(Command(
            "appearance",
            tr("Darstellung und Sprache"),
            Self::appearance,
        ));
        if self.private.is_none() {
            options.push(Command("my-providers", tr("Meine Anbieter"), |_| {
                providers::personal()
            }));
            options.push(Command(
                "workspaces",
                tr("Arbeitsverzeichnisse"),
                Self::workspace_storage,
            ));
            if self.account["role"] == "admin" {
                options.push(Command("model-server", tr("Modellserver"), |_| {
                    providers::server()
                }));
                options.push(Command("report", tr("Verbrauch aller Konten"), |_| {
                    report::open(false)
                }));
            }
        }
        if let Some(a) = self
            .chat
            .agent
            .as_ref()
            .filter(|_| self.private.is_none() && self.private_draft.is_none())
        {
            options.push(Command("branches", tr("Zweige"), Self::branches));
            if !self.chat.can_write() || self.chat.imported || a.role != "main" {
                options.extend([
                    Command("jobs", tr("Aufträge"), Self::jobs),
                    Command("usage", tr("Verbrauch"), Self::usage),
                ]);
                if !self.chat.imported {
                    options.push(Command("export", tr("Als HTML exportieren"), Self::export));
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
        if self.settings_route.is_some() {
            self.search_settings();
            return;
        }
        let actions: Vec<_> = self
            .quick_actions()
            .into_iter()
            .map(|Command(id, label, _)| json!({"id":id,"label":label}))
            .collect();
        let notify = self.web.notify.clone().unwrap();
        palette::open(json!({"commands":actions}), true, move |key| {
            notify(Event::QuickAction(key))
        });
    }

    pub(super) fn action_menu(
        &self,
        trigger: Button,
        anchor: Anchor,
        cx: &Context<Self>,
        include: impl Fn(&str) -> bool,
    ) -> impl IntoElement {
        let actions: Vec<_> = self
            .quick_actions()
            .into_iter()
            .filter(|command| include(command.0))
            .collect();
        let owner = cx.weak_entity();
        trigger
            .dropdown_menu_with_anchor(anchor, {
                let owner = owner.clone();
                move |mut menu, _, _| {
                    menu = menu.min_w(px(210.)).max_h(px(320.)).scrollable(true);
                    for &Command(key, label, _) in &actions {
                        let owner = owner.clone();
                        menu = menu.item(
                            PopupMenuItem::new(label)
                                .when(matches!(key, "delete" | "/close"), PopupMenuItem::danger)
                                .on_click(move |_, _, cx| {
                                    let _ = owner.update(cx, |workspace, cx| {
                                        workspace.quick_action(key);
                                        cx.notify();
                                    });
                                }),
                        );
                    }
                    menu
                }
            })
            .on_open_change(move |open, _, cx| {
                let _ = owner.update(cx, |workspace, cx| {
                    workspace.actions_open = *open;
                    cx.notify();
                });
            })
    }

    pub(super) fn quick_action(&mut self, key: &str) {
        forms::dismiss_command();
        self.actions_open = false;
        if key.starts_with("#/") {
            self.select_chat(key);
            return;
        }
        // Re-evaluate the live permissions. Unlike slash completion, a
        // shortcut must not clear an unrelated draft.
        if let Some(command) = self.quick_actions().into_iter().find(|c| c.0 == key) {
            self.menu = false;
            self.error = None;
            self.dispatch_command(command);
        }
    }

    fn matches(&self) -> Vec<Command> {
        let Some(prefix) = self.command.prefix.strip_prefix('/') else {
            return Vec::new();
        };
        if self.replying.is_some() {
            return Vec::new();
        }
        let mut choices: Vec<_> = self
            .choices()
            .into_iter()
            .filter(|choice| {
                choice.0.strip_prefix('/').is_some_and(|name| {
                    name.starts_with(prefix)
                        || name
                            .match_indices('-')
                            .any(|(i, _)| name[i + 1..].starts_with(prefix))
                })
            })
            .collect();
        choices.sort_by_key(|choice| !choice.0.starts_with(&self.command.prefix));
        choices
    }

    pub(super) fn commands(
        &self,
        gutter: f32,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let choices = self.matches();
        let selected = self.command.index(&choices);
        announce_selection(
            choices
                .get(selected)
                .map(|row| format!("{}, {}", row.0, row.1)),
        );
        if choices.is_empty() {
            return None;
        }
        let row_height = px(crate::appearance::CONTROL_HEIGHT);
        Some(
            div()
                .id("commands")
                .mx(px(gutter))
                .mb_2()
                .p_1()
                .bg(color(SURFACE))
                .flex_shrink_0()
                .rounded(px(12.))
                .border_1()
                .border_color(color(LINE))
                .child(
                    div()
                        .id("command-list")
                        .max_h(row_height * 6.)
                        .overflow_y_scroll()
                        .track_scroll(&self.command.scroll)
                        .children(choices.into_iter().enumerate().map(
                            |(index, Command(key, label, _))| {
                                control(key, cx, move |this| this.execute_command(key))
                                    .ghost()
                                    .selected(index == selected)
                                    .w_full()
                                    .h(row_height)
                                    .rounded(px(crate::appearance::CONTROL_RADIUS))
                                    .justify_start()
                                    .accessibility_label(format!("{key}, {label}"))
                                    .child(div().w(px(110.)).text_color(color(ACCENT)).child(key))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(label),
                                    )
                            },
                        )),
                ),
        )
    }

    pub(super) fn move_command(&mut self, event: &web_sys::KeyboardEvent) -> bool {
        if event.default_prevented()
            || event.is_composing()
            || event.shift_key()
            || event.alt_key()
            || event.ctrl_key()
            || event.meta_key()
        {
            return false;
        }
        let choices = self.matches();
        if choices.is_empty() {
            return false;
        }
        let position = self.command.index(&choices);
        let next = if event.key() == "ArrowUp" {
            (position + choices.len() - 1) % choices.len()
        } else {
            (position + 1) % choices.len()
        };
        event.prevent_default();
        self.command.selected = Some(choices[next].0);
        self.command.scroll.scroll_to_item(next);
        true
    }

    pub(super) fn run_command(&mut self) -> bool {
        if self.replying.is_some() {
            return false;
        }
        let (owner, draft) = self.web.draft();
        let continuing =
            self.private.is_none() && self.private_draft.is_none() && self.chat.can_continue();
        if let Some(question) = crate::composer::side_question(&draft)
            && ((self.can_open_side() || continuing)
                && self.chat.agent.as_ref().is_some_and(|a| a.id == owner)
                || self.private.is_none() && self.route == Route::Home && owner == HOME_DRAFT)
        {
            let owner = owner.to_owned();
            self.web.clear(&owner, &draft);
            self.command.clear();
            if continuing {
                self.continue_for("/side", question);
            } else {
                forms::command(|| self.open_side(question.to_owned()));
            }
            return true;
        }
        if self.command.prefix.is_empty() {
            return false;
        }
        if self.command.prefix != draft {
            self.command.clear();
            return false;
        }
        let choices = self.matches();
        let Some(command) = choices.get(self.command.index(&choices)) else {
            self.error = Some(tr("Befehl auswählen oder eine Nachricht schreiben.").into());
            return true;
        };
        self.execute_command_action(*command);
        true
    }

    fn execute_command(&mut self, key: &str) {
        if let Some(command) = self.matches().into_iter().find(|choice| choice.0 == key) {
            self.execute_command_action(command);
        }
    }

    fn execute_command_action(&mut self, command: Command) {
        let (owner, text) = self.web.draft();
        if text != self.command.prefix {
            return;
        }
        let target = owner.to_owned();
        self.web.clear(&target, &text);
        self.command.clear();
        self.error = None;
        self.dispatch_command(command);
    }

    fn dispatch_command(&mut self, command: Command) {
        let Command(key, _, run) = command;
        if self.private.is_none()
            && self.private_draft.is_none()
            && self.chat.can_continue()
            && command.needs_native_chat()
        {
            self.continue_for(key, "");
        } else if key.starts_with('/') {
            forms::command(|| run(self));
        } else {
            run(self);
        }
    }

    fn continue_for(&mut self, key: &str, question: &str) {
        if let Some(agent) = &self.chat.agent {
            self.request(
                "continueConversation",
                json!({"id":agent.id,"afterContinue":key,"sideQuestion":question}),
            );
        }
    }

    pub(super) fn run_continued_command(&mut self) {
        if self.private.is_none()
            && self.private_draft.is_none()
            && self.settings_route.is_none()
            && self.chat.can_write()
            && self
                .command_after_continue
                .as_ref()
                .is_some_and(|(id, _, _)| {
                    self.route == Route::Chat(id.clone())
                        && self
                            .chat
                            .agent
                            .as_ref()
                            .is_some_and(|agent| &agent.id == id)
                })
            && let Some((_, key, question)) = self.command_after_continue.take()
        {
            if key == "/side" {
                forms::command(|| self.open_side(question));
            } else {
                self.quick_action(&key);
            }
        }
    }

    fn machine_choice(&mut self) {
        if let Some(chat) = &self.private {
            let send = chat.control();
            forms::load("privateTargets", json!({}), move |data| {
                let options = create::locations(&data);
                if options.is_empty() {
                    return dialogs::notice(tr("Ausführungsort"), tr(create::NO_MACHINE));
                }
                let send = send.clone();
                Form::new(tr("Ausführungsort"), tr("Speichern"), "", json!({}))
                    .compact_picker(tr("Maschine oder Pool wählen"))
                    .select("target", tr("Maschine oder Pool"), options, &Value::Null)
                    .show(move |args| send(json!({"type":"placement","target":args["target"]})));
            });
            return;
        }
        if self.route == Route::Home || self.private_draft.is_some() {
            let (query, target) = if let Some(draft) = &self.private_draft {
                ("privateTargets", &draft.target)
            } else {
                ("placement", &self.home_target)
            };
            let current = json!(target);
            let notify = self.web.notify.clone().unwrap();
            forms::load(query, json!({}), move |data| {
                let mut options = create::locations(&data);
                if options.is_empty() && current.is_null() {
                    return dialogs::notice(tr("Ausführungsort"), tr(create::NO_MACHINE));
                }
                options.insert(0, (tr("Automatisch").into(), Value::Null));
                Form::new(tr("Ausführungsort"), tr("Übernehmen"), "", json!({}))
                    .compact_picker(tr("Maschine oder Pool wählen"))
                    .select("target", tr("Maschine oder Pool"), options, &current)
                    .show(move |args| {
                        notify(Event::HomeTarget(
                            args["target"].as_str().map(str::to_owned),
                        ));
                    });
            });
            return;
        }
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let id = agent.id.clone();
        forms::load("placement", json!({"id":id}), move |data| {
            let current = &data["agent"];
            let options = create::locations(&data);
            if options.is_empty() {
                return dialogs::notice(tr("Ausführungsort"), tr(create::NO_MACHINE));
            }
            let mut form = Form::new(
                tr("Ausführungsort"),
                tr("Speichern"),
                "setConversationTarget",
                json!({"id":id}),
            );
            if options.len() > 1 {
                form = form.note(tr(
                    "Das Arbeitsverzeichnis bleibt auf der jeweiligen Maschine.",
                ));
            }
            form.select(
                "target",
                tr("Maschine oder Pool"),
                options,
                &current["preferredTarget"],
            )
            .save();
        });
    }

    fn identity_key(&mut self) {
        if let Some(chat) = &self.private {
            (chat.keys())(false);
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
        if scope != forms::generation() || origin != location() || forms::is_open() {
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
    .readonly(tr("Öffentlicher Schlüssel, ML-DSA-44 / Ed25519"), primary);
    forms::copy(
        &form.controls,
        tr("Öffentlichen Schlüssel kopieren"),
        primary,
    );
    if private {
        form = form.note(tr(
            "Die privaten Schlüssel verfallen beim Schließen des Chats.",
        ))
    }
    if offer {
        form = form.check(
            "compatible",
            tr("Zusätzlich einen ECDSA-Schlüssel für ältere Server erzeugen"),
            false,
        );
    } else if !compatible.is_empty() {
        form = form.readonly(tr("Kompatibilitätsschlüssel, ECDSA P-521"), compatible);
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
