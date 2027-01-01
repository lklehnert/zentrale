mod access;
mod model_page;
mod navigation;
mod pages;
mod usage;
pub(super) use crate::settings_route::SettingsRoute;
use crate::settings_route::{Area, Detail};
pub(super) use pages::Preferences;
use pages::*;
mod domainshare;
mod overview;
mod search;
mod storage;
pub(super) use overview::list_row;
pub(super) use overview::{connection_list, connection_row, open as overview};
pub(super) use search::open as web_search;
mod vpn;
use super::*;
use forms::{load, rows, text};
use gpui_kit::{FontWeight, component::switch::Switch};
pub(super) use vpn::vpn;

const MEMORY: &str = "updateShortChatMemory";
const USERS: &str = "saveUser";

pub(super) fn pick(items: &[(&str, &str)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(label, key)| (label.to_string(), json!(key)))
        .collect()
}

fn segment<const N: usize>(
    id: &'static str,
    labels: [&'static str; N],
    icons: Option<[Glyph; N]>,
    selected: usize,
    cx: &mut Context<Workspace>,
    choose: fn(&mut Workspace, usize, &mut App),
) -> gpui_kit::Div {
    div()
        .flex()
        .flex_wrap()
        .max_w_full()
        .p(px(3.))
        .gap(px(2.))
        .rounded_lg()
        .bg(color(CODE))
        .children(labels.into_iter().enumerate().map(|(i, label)| {
            let active = i == selected;
            let tone = if active { ACCENT } else { MUTED };
            kit_button((id, i))
                .ghost()
                .h(px(34.))
                .px_2()
                .gap_1()
                .accessibility_label(label)
                .selected(active)
                .when(active, |b| b.bg(color(SURFACE)).shadow_sm())
                .when_some(icons, |b, icons| b.child(icon(icons[i], 15., tone)))
                .child(
                    div()
                        .text_sm()
                        .text_color(color(tone))
                        .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(label),
                )
                .on_click(cx.listener(move |workspace, _, _, cx| {
                    if !active {
                        choose(workspace, i, cx);
                        cx.notify();
                    }
                }))
        }))
}

pub(super) fn memory() {
    load("shortChatMemory", json!({}), |data| {
        let state = &data["shortChatMemory"];
        let Some(revision) = state["revision"].as_u64() else {
            return Form::new(tr("Erinnerungen"), tr("Schließen"), "", json!({}))
                .settings_page()
                .error(tr("Konto nicht verfügbar."))
                .save();
        };
        let enabled = state["enabled"] == true;
        let form=Form::new(tr("Erinnerungen"),tr("Erinnerungen verwenden"),MEMORY,
            json!({"revision":revision,"action":if enabled {"disable"}else{"enable"}}))
            .settings_page()
            .note(tr("Reguläre Chats senden aktive Erinnerungen an das gewählte Modell. Vorschläge musst du zuerst bestätigen. Private Chats verwenden keine Erinnerungen."));
        add_button(&form.controls, tr("Erinnerung hinzufügen"), move || {
            forms::close();
            edit_memory(revision, &Value::Null, false);
        });

        let entries = rows(state, "entries");
        if entries.is_empty() {
            forms::append(&form.controls, "p", tr("Noch keine Erinnerungen."));
        }
        for (index, entry) in entries.iter().rev().enumerate() {
            let (description, actions) = overview::list_row(&form.controls);
            if entry["pending"] == true {
                forms::append(&description, "strong", tr("Lernvorschlag"));
            }
            forms::append(&description, "span", text(entry, "text"));
            for (name, glyph, delete) in [
                (tr("Bearbeiten"), Glyph::Pencil, false),
                (tr("Löschen"), Glyph::Trash, true),
            ] {
                let item = entry.clone();
                let label = format!("{name}, {} {}", tr("Erinnerung"), index + 1);
                overview::row_icon(&actions, glyph, name, &label, move || {
                    forms::close();
                    edit_memory(revision, &item, delete)
                });
            }
        }
        form.toggle(enabled, |_| memory());
    })
}

fn edit_memory(revision: u64, entry: &Value, delete: bool) {
    memory_form(revision, entry, delete)
        .on_dismiss(memory)
        .show(|_| memory())
}

fn memory_form(revision: u64, entry: &Value, delete: bool) -> Form {
    let args =
        json!({"revision":revision,"action":if delete{"delete"}else{"save"},"id":entry["id"]});
    let content = text(entry, "text");
    if delete {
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
        let form = Form::new(title, action, MEMORY, args)
            .multiline("text", tr("Erinnerung"), content)
            .placeholder("text", tr("Antworte mir auf Deutsch."));
        form.control::<web_sys::Element>("text")
            .set_attribute("required", "")
            .unwrap();
        form
    }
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
        .settings_page()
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
        .settings_page()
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
        .settings_page()
        .field("packages", tr("PyPI-Paketnamen"), "list", &names)
        .note(tr(
            "Paketnamen mit Kommas trennen. Neue MicroVMs übernehmen die Liste.",
        ))
        .save()
    })
}
