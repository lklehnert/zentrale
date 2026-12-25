mod overview;
mod search;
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
        let mut tabs = div()
            .flex()
            .items_center()
            .gap_4()
            .border_b_1()
            .border_color(color(LINE));
        for (is_admin, title) in [(false, tr("Persönlich")), (true, "Administration")] {
            if is_admin && !admin {
                continue;
            }
            let active = global == is_admin;
            tabs = tabs.child(
                div()
                    .id(title)
                    .py_3()
                    .text_sm()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(color(if active { ACCENT } else { MUTED }))
                    .cursor_pointer()
                    .hover(|d| d.text_color(color(ACCENT)))
                    .when(active, |d| d.border_b_2().border_color(color(ACCENT)))
                    .child(title)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.admin_settings = is_admin;
                        cx.notify()
                    })),
            );
        }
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
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(tr("Einstellungen")),
                    )
                    .child(icon_button(CLOSE, cx, |this| this.settings_open = false)),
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
        let rows = if global {
            rows.child(option(tr("Benutzer"), USER, cx, |_| overview("accounts")))
                .child(option(tr("Verbrauch"), CHART, cx, |_| report::open()))
                .child(option(tr("Modellfreigaben"), LAYERS, cx, |_| {
                    models::releases::open(false)
                }))
                .child(option(tr("Globale Anbieter"), LINK, cx, |_| {
                    providers::list(String::new())
                }))
                .child(option("Humanizer", EDIT, cx, |_| models::humanizer()))
                .child(option(tr("Unterhaltungen"), BUBBLE, cx, |_| {
                    short_chat_settings()
                }))
                .child(option(tr("Private Chats"), LOCK, cx, |_| {
                    models::private_settings()
                }))
                .child(option(tr("Globale Maschinen"), SERVER, cx, |this| {
                    this.machines(false)
                }))
                .child(option(tr("Globale SSH-Schlüssel"), KEY, cx, |_| {
                    keys::open(false, false)
                }))
                .child(option("VPN", SHIELD, cx, |_| vpn()))
                .child(option(tr("Wissen und Dienste"), BOOK, cx, |_| {
                    services::open()
                }))
                .child(option(tr("Websuche"), SEARCH, cx, |_| web_search()))
                .child(option(tr("Dateifreigaben"), CLIP, cx, |_| shares()))
        } else {
            rows.child(option(
                tr("Darstellung und Sprache"),
                SETTINGS,
                cx,
                Self::appearance,
            ))
            .child(option(tr("Erinnerungen"), BOOK, cx, |_| memory()))
            .child(option(tr("Meine Modellstandards"), LAYERS, cx, |_| {
                models::releases::open(true)
            }))
            .child(option(tr("Meine Anbieter"), LINK, cx, |this| {
                providers::list(text(&this.account, "id").to_owned())
            }))
            .child(option(tr("Verbindungen"), FORK, cx, Self::identity))
            .child(option(tr("Maschinen und Pools"), SERVER, cx, |this| {
                this.machines(true)
            }))
            .child(option(tr("SSH-Schlüssel"), KEY, cx, |_| {
                keys::open(true, false)
            }))
        };
        div()
            .flex()
            .justify_center()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(page.child(rows))
    }
}
const USER: &str = "M16 8a4 4 0 1 1-8 0 4 4 0 1 1 8 0ZM4 21q0-7 8-7t8 7";
const CHART: &str = "M5 19v-7m7 7V4m7 15V9";
const LAYERS: &str = "m3 8 9-5 9 5-9 5ZM3 12l9 5 9-5M3 16l9 5 9-5";
const SERVER: &str = "M3 4h18v6H3ZM3 14h18v6H3ZM7 7h1m-1 10h1";
const KEY: &str = "M21 8a5 5 0 0 1-6.5 4.8L7 20H3v-4l8-7A5 5 0 1 1 21 8ZM16 8h.1";
const BOOK: &str = "M5 3h14v18H5q-2 0-2-2V5q0-2 2-2ZM3 19q0-2 2-2h14M8 3v14";
const LINK: &str = "m10 13 4-4M7 10l-2 2a5 5 0 0 0 7 7l2-2M10 7l2-2a5 5 0 0 1 7 7l-2 2";

fn option(
    title: &'static str,
    path: &'static str,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> impl IntoElement {
    div()
        .id(title)
        .flex()
        .flex_shrink_0()
        .h(px(57.))
        .items_center()
        .gap_3()
        .px_3()
        .rounded_lg()
        .cursor_pointer()
        .hover(|d| d.bg(color(NAVIGATION)))
        .child(icon(path, 20., MUTED))
        .child(div().flex_1().child(title))
        .child(icon("m9 6 6 6-6 6", 16., MUTED))
        .on_click(cx.listener(move |this, _, _, cx| {
            click(this);
            cx.notify()
        }))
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
        .search_service(&data["webSettings"], false)
        .save()
    })
}
