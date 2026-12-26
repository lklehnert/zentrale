mod overview;
mod search;
mod storage;
pub(super) use overview::open as overview;
mod shares;
pub(super) use shares::shares;
mod services;
mod vpn;
use super::*;
use forms::{load, rows, text};
pub(super) use vpn::vpn;

const MEMORY: &str = "updateShortChatMemory";
const USERS: &str = "saveUser";

pub(super) fn pick(items: &[(&str, &str)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(label, key)| (label.to_string(), json!(key)))
        .collect()
}

impl Workspace {
    pub(super) fn appearance(&mut self) {
        let notify = self.web.notify.clone().unwrap();
        let form = Form::new(
            tr("Darstellung und Sprache"),
            tr("Schließen"),
            "",
            json!({}),
        );
        crate::appearance::controls(&form.controls, true, move |_| {
            forms::element("heading").set_text_content(Some(tr("Darstellung und Sprache")));
            forms::element("apply").set_text_content(Some(tr("Schließen")));
            notify(Event::Appearance);
        });
        form.save();
        forms::element("dismiss")
            .unchecked_into::<web_sys::HtmlButtonElement>()
            .set_hidden(true);
    }

    pub(super) fn settings(&self, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let admin = self.account["role"] == "admin";
        let global = admin && self.admin_settings;
        let tabs = gpui_kit::component::tab::TabBar::new("settings-tabs")
            .underline()
            .child(tr("Persönlich"))
            .child("Administration")
            .selected_index(usize::from(global))
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                this.admin_settings = *index == 1;
                cx.notify()
            }));
        let mut page = div()
            .flex()
            .flex_col()
            .flex_1()
            .max_w(px(720.))
            .min_w_0()
            .h_full()
            .px(px(if narrow { 16. } else { 36. }))
            .pt(px(if narrow { 12. } else { 40. }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pb_3()
                    .child(
                        div()
                            .text_size(px(if narrow { 23. } else { 28. }))
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .child(tr("Einstellungen")),
                    )
                    .child(icon_button(Glyph::X, cx, |this| this.settings_open = false)),
            );
        if admin {
            page = page.child(tabs);
        }
        let rows = div()
            .id(if global {
                "admin-options"
            } else {
                "personal-options"
            })
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pt_2()
            .pb_6();
        type Setting = (&'static str, Glyph, fn(&mut Workspace));
        let options: &[Setting] = if global {
            &[
                (tr("Benutzer"), Glyph::User, |_| overview("accounts")),
                (tr("Verbrauch aller Konten"), Glyph::ChartColumn, |_| {
                    report::open(false)
                }),
                (tr("Modellfreigaben"), Glyph::Layers, |_| {
                    models::releases::open(false)
                }),
                (tr("Globale Anbieter"), Glyph::Link, |_| providers::server()),
                (tr("Globale Git-Anbieter"), Glyph::GitFork, |_| {
                    git::providers(true)
                }),
                ("Humanizer", Glyph::Pencil, |_| models::humanizer()),
                (tr("Unterhaltungen"), Glyph::MessageSquare, |_| {
                    short_chat_settings()
                }),
                (tr("Private Chats"), Glyph::Lock, |_| {
                    models::private_settings()
                }),
                (tr("Globale Maschinen"), Glyph::Server, |w| {
                    w.machines(false)
                }),
                (tr("Globale SSH-Schlüssel"), Glyph::Key, |_| {
                    keys::open(false, false)
                }),
                ("VPN", Glyph::ShieldAlert, |_| vpn()),
                (tr("Wissen und Dienste"), Glyph::BookOpen, |_| {
                    services::open()
                }),
                (tr("Websuche"), Glyph::Search, |_| web_search()),
                (tr("Dateifreigaben"), Glyph::Paperclip, |_| shares()),
            ]
        } else {
            &[
                (
                    tr("Darstellung und Sprache"),
                    Glyph::Settings,
                    Self::appearance,
                ),
                (tr("Erinnerungen"), Glyph::BookOpen, |_| memory()),
                (tr("Meine Modellstandards"), Glyph::Layers, |_| {
                    models::releases::open(true)
                }),
                (tr("Meine Anbieter"), Glyph::Link, |_| providers::personal()),
                (tr("Verbindungen"), Glyph::GitFork, Self::identity),
                (tr("Maschinen und Pools"), Glyph::Server, |w| {
                    w.machines(true)
                }),
                (tr("Arbeitsverzeichnisse"), Glyph::Folder, |_| {
                    storage::open()
                }),
                (tr("SSH-Schlüssel"), Glyph::Key, |_| {
                    keys::open(true, false)
                }),
                (tr("Mein Verbrauch"), Glyph::ChartColumn, |_| {
                    report::open(true)
                }),
            ]
        };
        let rows = rows.children(options.iter().map(|&(title, glyph, click)| {
            control(title, cx, click)
                .ghost()
                .w_full()
                .h(px(53.))
                .justify_start()
                .accessibility_label(title)
                .child(icon(glyph, 19., MUTED))
                .child(div().flex_1().child(title))
                .child(icon(Glyph::ChevronRight, 16., MUTED))
        }));
        div()
            .flex()
            .justify_center()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(page.child(rows))
    }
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
                    "Benutzername mit 1–64 Zeichen, beginnend mit einem Buchstaben oder einer Zahl. Erlaubt sind auch Punkt, Bindestrich und Unterstrich.",
                ),
                config::PASSWORD_ERROR => tr("Das Passwort muss 10–1024 Bytes lang sein."),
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
                format!("{} · {label}", if name.is_empty() { id } else { name }),
                json!(format!("{kind}:{id}")),
            )
        })
        .collect()
}

pub(super) fn grants(user: Value) {
    let args = json!({"id":user["id"]});
    load("grants", args.clone(), move |data| {
        let options = targets(&data);
        let title = format!(
            "{} · @{}",
            tr("Maschinenfreigaben"),
            text(&user, "username")
        );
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
        let mut choices = pick(&[
            (tr("Deaktiviert"), "disabled"),
            (tr("Zentrale (lokal)"), "local"),
        ]);
        choices.extend(targets(&data));
        let current = &settings["vmTarget"];
        if !text(settings, "vmTarget").is_empty() && !choices.iter().any(|(_, key)| key == current)
        {
            choices.push((
                format!("{} · {}", text(settings, "vmTarget"), tr("Nicht verfügbar")),
                current.clone(),
            ));
        }
        Form::new(tr("Reguläre Chats konfigurieren"),tr("Speichern"),
                "saveShortChatSettings",json!({}))
                .select("input.vmTarget",tr("VM-Ziel für reguläre Chats"),choices,current)
                .note(tr("Die MicroVM startet erst beim ersten Befehl."))
                .field("input.retentionDays",tr("Chat-Aufbewahrung (Tage)"),"days",&settings["retentionDays"].to_string())
                .note(tr("Angeheftete Chats bleiben erhalten. Jede Nachricht startet die Frist neu. Nach dem Lösen bleibt mindestens die halbe Frist."))
                .field("input.vmLifetimeDays",tr("VM-Lebensdauer (Tage)"),"days",&settings["vmLifetimeDays"].to_string())
                .note(tr("Nach Ablauf werden VMs und Arbeitsdateien gelöscht. Chat-Anhänge bleiben erhalten.")).save()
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
