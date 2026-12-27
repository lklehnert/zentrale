pub(super) mod access;
mod domainshare;
mod overview;
mod search;
mod storage;
pub(super) use overview::open as overview;
mod vpn;
use super::*;
use forms::{load, rows, text};
use gpui_kit::component::{
    button::Button,
    group_box::GroupBoxVariant,
    label::Label,
    setting::{
        SelectIndex, SettingField, SettingGroup, SettingItem, SettingPage, Settings, SettingsState,
    },
    tab::TabBar,
    toolbar::Toolbar,
};
pub(super) use vpn::vpn;

const MEMORY: &str = "updateShortChatMemory";
const USERS: &str = "saveUser";

pub(super) fn pick(items: &[(&str, &str)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(label, key)| (label.to_string(), json!(key)))
        .collect()
}

type SettingLink = (&'static str, Glyph, fn(&mut Workspace));

fn setting_group(
    title: &'static str,
    links: &[SettingLink],
    cx: &Context<Workspace>,
) -> SettingGroup {
    let owner = cx.weak_entity();
    SettingGroup::new()
        .title(title)
        .items(links.iter().map(|&(label, glyph, action)| {
            let owner = owner.clone();
            SettingItem::render(move |_, _, _| {
                let owner = owner.clone();
                Button::new(label)
                    .ghost()
                    .w_full()
                    .justify_start()
                    .accessibility_label(label)
                    .child(icon(glyph, 17., MUTED))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(label),
                    )
                    .child(icon(Glyph::ChevronRight, 14., MUTED))
                    .on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |workspace, cx| {
                            action(workspace);
                            cx.notify();
                        });
                    })
            })
            .keywords([label])
        }))
}

impl Workspace {
    pub(super) fn workspace_storage(&mut self) {
        storage::open();
    }

    pub(super) fn appearance(&mut self) {
        self.menu = false;
        self.settings_access = None;
        self.settings_view = None;
        self.settings_open = true;
    }

    pub(super) fn settings(
        &mut self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        if self.settings_access.is_some() {
            return self.access_settings(width, cx).into_any_element();
        }
        let compact = width < 620.;
        let admin = self.account["role"] == "admin";
        let page_heading = div()
            .when(compact, |heading| heading.hidden().h_0().p_0().border_0())
            .style()
            .clone();
        let personal = SettingPage::new(tr("Persönlich"))
            .header_style(&page_heading)
            .icon(Glyph::User)
            .group(display_settings(cx))
            .group(setting_group(
                tr("Zugriff"),
                &[
                    (tr("Maschinen und SSH-Schlüssel"), Glyph::Server, |w| {
                        w.open_access(access::Section::Machines, true)
                    }),
                    (tr("Verbindungen"), Glyph::GitFork, Self::identity),
                    (
                        tr("Arbeitsverzeichnisse"),
                        Glyph::Folder,
                        Self::workspace_storage,
                    ),
                ],
                cx,
            ))
            .group(setting_group(
                tr("Modelle"),
                &[
                    (tr("Meine Modellstandards"), Glyph::Layers, |_| {
                        models::releases::open(true)
                    }),
                    (tr("Meine Anbieter"), Glyph::Link, |_| providers::personal()),
                    (tr("Erinnerungen"), Glyph::BookOpen, |_| memory()),
                ],
                cx,
            ))
            .group(setting_group(
                tr("Konto"),
                &[(tr("Mein Verbrauch"), Glyph::ChartColumn, |_| {
                    report::open(true)
                })],
                cx,
            ));

        let state = self
            .settings_view
            .get_or_insert_with(|| cx.new(|cx| SettingsState::new(window, cx)))
            .clone();
        let settings = Settings::new(if compact {
            "compact-settings"
        } else {
            "workspace-settings"
        })
        .state(&state)
        .sidebar_width(px(if compact { 0. } else { 216. }))
        .sidebar_size_range(if compact {
            px(0.)..px(0.)
        } else {
            px(180.)..px(280.)
        })
        .sidebar_style(div().when(compact, |d| d.hidden()).style())
        .searchable(!compact)
        .with_group_variant(GroupBoxVariant::Outline)
        .page(personal)
        .when(admin, |settings| {
            settings.page(
                SettingPage::new("Administration")
                    .header_style(&page_heading)
                    .icon(Glyph::Settings)
                    .group(setting_group(
                        tr("Modelle"),
                        &[
                            (tr("Modellfreigaben"), Glyph::Layers, |_| {
                                models::releases::open(false)
                            }),
                            (tr("Globale Anbieter"), Glyph::Link, |_| providers::server()),
                            ("Humanizer", Glyph::Pencil, |_| models::humanizer()),
                            (tr("Websuche"), Glyph::Search, |_| web_search()),
                        ],
                        cx,
                    ))
                    .group(setting_group(
                        tr("Unterhaltungen"),
                        &[
                            (tr("Unterhaltungen"), Glyph::MessageSquare, |_| {
                                short_chat_settings()
                            }),
                            (tr("Private Chats"), Glyph::Lock, |_| {
                                models::private_settings()
                            }),
                            (tr("Systemanweisungen"), Glyph::BookOpen, |_| {
                                system_prompt()
                            }),
                        ],
                        cx,
                    ))
                    .group(setting_group(
                        tr("Zugriff"),
                        &[
                            (tr("Globale Git-Anbieter"), Glyph::GitFork, |_| {
                                git::providers(true)
                            }),
                            (tr("Maschinen und SSH-Schlüssel"), Glyph::Server, |w| {
                                w.open_access(access::Section::Machines, false)
                            }),
                            (tr("Python-Pakete für MicroVMs"), Glyph::FileCode, |_| {
                                vm_python()
                            }),
                            (tr("Dateifreigaben"), Glyph::Folder, |_| domainshare::open()),
                            ("VPN", Glyph::ShieldAlert, |_| vpn()),
                        ],
                        cx,
                    ))
                    .group(setting_group(
                        tr("Konto"),
                        &[
                            (tr("Benutzer"), Glyph::User, |_| overview("accounts")),
                            (tr("Verbrauch aller Konten"), Glyph::ChartColumn, |_| {
                                report::open(false)
                            }),
                        ],
                        cx,
                    )),
            )
        });

        div()
            .id("settings")
            .flex()
            .flex_col()
            .size_full()
            .child(
                Toolbar::new("settings-header")
                    .min_h(px(58.))
                    .px_4()
                    .border_b_1()
                    .border_color(color(LINE))
                    .child(
                        control("close-settings", cx, |workspace| {
                            workspace.settings_open = false
                        })
                        .ghost()
                        .icon(Glyph::ArrowLeft)
                        .tooltip(tr("Zurück zu Unterhaltungen"))
                        .accessibility_label(tr("Zurück zu Unterhaltungen")),
                    )
                    .content(Label::new(tr("Einstellungen")).text_lg()),
            )
            .when(compact && admin, |view| {
                let page = state.read(cx).selected_index().page_ix;
                view.child(
                    TabBar::new("settings-scope")
                        .underline()
                        .px_4()
                        .child(tr("Persönlich"))
                        .child("Administration")
                        .selected_index(page)
                        .on_click(cx.listener(move |_, page: &usize, _, cx| {
                            state.update(cx, |state, cx| {
                                state.set_selected_index(
                                    SelectIndex {
                                        page_ix: *page,
                                        group_ix: None,
                                    },
                                    cx,
                                )
                            });
                            cx.notify();
                        })),
                )
            })
            .child(div().flex_1().min_h_0().child(settings))
            .into_any_element()
    }
}

fn display_settings(cx: &Context<Workspace>) -> SettingGroup {
    let owner = cx.weak_entity();
    let update =
        move |change: fn(&mut crate::appearance::Display, bool), value: bool, cx: &mut App| {
            let mut display = crate::appearance::current();
            change(&mut display, value);
            display.save();
            apply_theme(cx);
            let _ = owner.update(cx, |_, cx| cx.notify());
        };
    SettingGroup::new()
        .title(tr("Darstellung und Sprache"))
        .item(SettingItem::new(
            tr("Sprache"),
            SettingField::dropdown(
                vec![
                    ("de".into(), "Deutsch".into()),
                    ("en".into(), "English".into()),
                ],
                |_| crate::appearance::current().locale().into(),
                {
                    let update = update.clone();
                    move |value, cx| {
                        update(
                            |display, english| display.english = english,
                            value == "en",
                            cx,
                        )
                    }
                },
            ),
        ))
        .item(SettingItem::new(
            tr("Design"),
            SettingField::dropdown(
                vec![
                    ("light".into(), tr("Hell").into()),
                    ("dark".into(), tr("Dunkel").into()),
                ],
                |_| crate::appearance::current().theme().into(),
                {
                    let update = update.clone();
                    move |value, cx| {
                        update(|display, dark| display.dark = dark, value == "dark", cx)
                    }
                },
            ),
        ))
        .item(SettingItem::new(
            tr("Diagnosedetails im Verlauf"),
            SettingField::switch(
                |_| crate::appearance::current().diagnostics,
                move |value, cx| {
                    update(
                        |display, diagnostics| display.diagnostics = diagnostics,
                        value,
                        cx,
                    )
                },
            ),
        ))
}

pub(super) fn memory() {
    load("shortChatMemory", json!({}), |data| {
        let state = &data["shortChatMemory"];
        let Some(revision) = state["revision"].as_u64() else {
            return Form::new(tr("Erinnerungen"), tr("Schließen"), "", json!({}))
                .error(tr("Konto nicht verfügbar."))
                .save();
        };
        let enabled = state["enabled"] == true;
        let form=Form::new(tr("Erinnerungen"),tr("Erinnerungen verwenden"),MEMORY,
            json!({"revision":revision,"action":if enabled {"disable"}else{"enable"}}))
            .note(tr("Reguläre Chats senden aktive Erinnerungen an das gewählte Modell. Vorschläge musst du zuerst bestätigen. Private Chats verwenden keine Erinnerungen."))
            .secondary(tr("Erinnerung hinzufügen"),move||edit_memory(revision,&Value::Null,false));

        let entries = rows(state, "entries");
        if entries.is_empty() {
            forms::append(&form.controls, "p", tr("Noch keine Erinnerungen."));
        }
        for entry in entries.iter().rev() {
            let row = forms::append(&form.controls, "article", "");
            if entry["pending"] == true {
                forms::append(&row, "strong", tr("Lernvorschlag"));
            }
            forms::append(&row, "p", text(entry, "text"));
            for (name, delete) in [(tr("Bearbeiten"), false), (tr("Löschen"), true)] {
                let item = entry.clone();
                Form::button(&row, name, move || {
                    forms::close();
                    edit_memory(revision, &item, delete)
                });
            }
        }
        form.toggle(enabled, |_| memory());
    })
}

fn edit_memory(revision: u64, entry: &Value, delete: bool) {
    let args =
        json!({"revision":revision,"action":if delete{"delete"}else{"save"},"id":entry["id"]});
    let content = text(entry, "text");
    let form = if delete {
        Form::new(tr("Erinnerung löschen"), tr("Löschen"), MEMORY, args).note(content)
    } else {
        let title = if entry.is_null() {
            tr("Erinnerung hinzufügen")
        } else {
            tr("Erinnerung bearbeiten")
        };
        let action = if entry["pending"] == true {
            crate::appearance::variant("Übernehmen", "Accept")
        } else {
            tr("Speichern")
        };
        let form =
            Form::new(title, action, MEMORY, args).multiline("text", tr("Erinnerung"), content);
        form.control::<web_sys::Element>("text")
            .set_attribute("required", "")
            .unwrap();
        form
    };
    form.on_dismiss(memory).show(|_| memory())
}

pub(super) fn account(user: Value, oidc: bool) {
    let existing = !text(&user, "id").is_empty();
    let title = if existing {
        tr("Benutzer bearbeiten")
    } else {
        tr("Benutzer hinzufügen")
    };
    let mut form = Form::new(title, tr("Speichern"), USERS, json!({"input":user}));
    if existing {
        form = form.note(text(&user, "username"));
    } else {
        form = form.field("input.username", tr("Benutzername"), "text", "");
    }
    if oidc && !existing {
        form = form.field("oidcSubject", "OpenID Connect Subject (sub)", "text", "");
    } else if !oidc {
        let (title, kind) = if existing {
            (tr("Neues Passwort (optional)"), "new-password?")
        } else {
            (tr("Passwort"), "new-password")
        };
        form = form.field("password", title, kind, "");
    }
    if user["id"] != "initial-admin" {
        form = form.select(
            "input.role",
            tr("Rolle"),
            pick(&[(tr("Benutzer"), "user"), ("Admin", "admin")]),
            &user["role"],
        );
        if existing {
            form = form.check(
                "input.disabled",
                tr("Konto deaktivieren"),
                user["disabled"] == true,
            );
        }
    }
    form.field(
        "input.name",
        tr("Anzeigename"),
        "blank",
        text(&user, "name"),
    )
    .field(
        "input.monthlyTokenLimit",
        tr("Tokens pro Monat"),
        "tokens",
        &user["monthlyTokenLimit"].to_string(),
    )
    .field(
        "input.monthlyCostLimit",
        tr("USD pro Monat"),
        "cost",
        &user["monthlyCostLimit"].to_string(),
    )
    .note(tr("0 bedeutet kein Limit."))
    .prepare(move |args| {
        use zentrale_engine::config;
        let mut user = args["input"].take();
        let result = config::account(
            &mut user,
            oidc,
            text(args, "oidcSubject"),
            text(args, "password").len(),
        );
        args["input"] = user;
        result.map_err(|why| {
            match why {
                config::USERNAME_ERROR => tr(
                    "Benutzername mit 1-64 Zeichen, beginnend mit einem Buchstaben oder einer Zahl. Erlaubt sind auch Punkt, Bindestrich und Unterstrich.",
                ),
                config::PASSWORD_ERROR => tr("Das Passwort muss 10-1024 Bytes lang sein."),
                "invalid display name" => tr(
                    "Anzeigename mit höchstens 256 Bytes ohne Steuerzeichen eingeben.",
                ),
                "a valid OpenID Connect subject is required" => tr(
                    "OpenID Connect Subject mit höchstens 255 Bytes ohne Steuerzeichen eingeben.",
                ),
                _ => why,
            }
            .into()
        })
    })
    .save()
}

pub(super) fn system_prompt() {
    load("shortChatSystemPrompt", json!({}), |data| {
        Form::new(
            tr("Systemprompt ergänzen"),
            tr("Speichern"),
            "saveShortChatSystemPrompt",
            json!({}),
        )
        .multiline(
            "prompt",
            tr("Zusätzliche Anweisungen für reguläre Chats"),
            text(&data, "shortChatSystemPrompt"),
        )
        .note(tr(
            "Diese Anweisungen gelten für alle regulären Unterhaltungen.",
        ))
        .save()
    });
}

pub(super) fn targets(data: &Value) -> Vec<(String, Value)> {
    rows(data, "targets")
        .iter()
        .map(|target| {
            let kind = text(target, "kind");
            let label = if kind == "pool" {
                "Pool"
            } else {
                tr("Maschine")
            };
            let id = text(target, "id");
            let name = text(target, "name");
            (
                format!("{}, {label}", if name.is_empty() { id } else { name }),
                json!(format!("{kind}:{id}")),
            )
        })
        .collect()
}

pub(super) fn grants(user: Value) {
    let args = json!({"id":user["id"]});
    load("grants", args.clone(), move |data| {
        let options = targets(&data);
        let title = format!("{}, @{}", tr("Maschinenfreigaben"), text(&user, "username"));
        if options.is_empty() {
            Form::new(&title, tr("Schließen"), "", json!({}))
                .note(tr("Keine Maschinen oder Pools eingerichtet."))
                .save();
            return;
        }
        Form::new(&title,tr("Speichern"),
            "setTargetGrants",args)
            .note(tr("Bestehende Arbeitsorte bleiben unverändert. Chats benötigen Maschinen mit verwalteter MicroVM."))
            .checks("targets",options,rows(&data,"grants")).save();
    })
}

pub(super) fn short_chat_settings() {
    load("shortChatSettings", json!({}), |data| {
        let settings = &data["shortChatSettings"];
        Form::new(
            tr("Aufbewahrung regulärer Chats"),
            tr("Speichern"),
            "saveShortChatSettings",
            json!({}),
        )
        .field(
            "input.retentionDays",
            tr("Chat-Aufbewahrung (Tage)"),
            "days",
            &settings["retentionDays"].to_string(),
        )
        .note(tr("Angeheftete Chats bleiben erhalten. Deine Nachrichten starten die Frist neu. Nach dem Lösen bleibt mindestens die halbe Frist."))
        .save()
    })
}

pub(super) fn web_search() {
    load("webSettings", json!({}), |data| {
        Form::new(
            tr("Websuche konfigurieren"),
            tr("Speichern"),
            "saveWebSettings",
            json!({}),
        )
        .search_service(&data["webSettings"])
        .save()
    })
}

fn vm_python() {
    load("vmPythonSettings", json!({}), |data| {
        let names = rows(&data["vmPythonSettings"], "packages")
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        Form::new(
            tr("Python-Pakete für MicroVMs"),
            tr("Speichern"),
            "saveVmPythonSettings",
            json!({}),
        )
        .field("packages", tr("PyPI-Paketnamen"), "list", &names)
        .note(tr(
            "Paketnamen mit Kommas trennen. Neue MicroVMs übernehmen die Liste.",
        ))
        .save()
    })
}
