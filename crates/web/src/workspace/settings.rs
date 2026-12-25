mod search;
mod shares;
pub(super) use shares::shares;
mod services;
mod vpn;
use super::*;
use forms::{load, rows, text};
pub(super) use services::{documents, mail};
pub(super) use vpn::vpn;

const MEMORY: &str = "mutation($revision:Int!,$action:String!,$id:String,$text:String){
    updateShortChatMemory(revision:$revision,action:$action,id:$id,text:$text){revision}}";
const USERS: &str = "mutation($input:UserInput!,$password:String,$oidcSubject:String){
    saveUser(input:$input,password:$password,oidcSubject:$oidcSubject){id}}";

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

    pub(super) fn settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let admin = self.account["role"] == "admin";
        div()
            .id("settings")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_1()
            .child(section(tr("Persönlich")))
            .child(button(tr("Verbindungen"), false, cx, Self::identity))
            .child(button(tr("Erinnerungen"), false, cx, |_| memory()))
            .child(button(tr("SSH-Schlüssel"), false, cx, |_| {
                keys::open(true, false)
            }))
            .child(button(tr("Maschinen und Pools"), false, cx, |this| {
                this.machines(true)
            }))
            .child(button(tr("Meine Anbieter"), false, cx, |this| {
                providers::list(text(&this.account, "id").to_owned())
            }))
            .child(button(
                tr("Darstellung und Sprache"),
                false,
                cx,
                Self::appearance,
            ))
            .when(admin, |d| {
                d.child(button(tr("Meine Modellstandards"), false, cx, |_| {
                    models::releases::open(true)
                }))
                .child(section("Administration"))
                .child(button(tr("Verbrauch"), false, cx, |_| report::open()))
                .child(button(tr("Benutzer"), false, cx, |_| users()))
                .child(button(tr("Globale SSH-Schlüssel"), false, cx, |_| {
                    keys::open(false, false)
                }))
                .child(button(tr("Globale Maschinen"), false, cx, |this| {
                    this.machines(false)
                }))
                .child(button("Humanizer", false, cx, |_| models::humanizer()))
                .child(button(tr("Globale Anbieter"), false, cx, |_| {
                    providers::list(String::new())
                }))
                .child(button(tr("Private Chats"), false, cx, |_| {
                    models::private_settings()
                }))
                .child(button(tr("Modellfreigaben"), false, cx, |_| {
                    models::releases::open(false)
                }))
                .child(button(tr("Unterhaltungen"), false, cx, |_| {
                    short_chat_settings()
                }))
                .child(button(tr("Wissen und Dienste"), false, cx, |_| {
                    services::open()
                }))
                .child(button(tr("Websuche"), false, cx, |_| web_search()))
                .child(button("VPN", false, cx, |_| vpn()))
                .child(button(tr("Maschinenfreigaben"), false, cx, |_| {
                    machine_grants()
                }))
            })
    }
}

pub(super) fn memory() {
    load(
        "{shortChatMemory{enabled revision entries{id text pending}}}",
        json!({}),
        |data| {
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
        },
    )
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

fn users() {
    load(
        "{status{oidc} users{id username name role disabled monthlyCostLimit monthlyTokenLimit}}",
        json!({}),
        |data| {
            let oidc = data["status"]["oidc"] == true;
            let mut options = vec![(
                tr("Benutzer hinzufügen").to_owned(),
                json!({"role":"user","monthlyTokenLimit":0,"monthlyCostLimit":0}),
            )];
            options.extend(
                rows(&data, "users")
                    .iter()
                    .map(|u| (text(u, "username").to_owned(), u.clone())),
            );
            Form::new(tr("Benutzer"), tr("Weiter"), "", json!({})).choose(
                tr("Konto"),
                options,
                move |user| account(user, oidc),
            )
        },
    )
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
    load("{shortChatSystemPrompt}", json!({}), |data| {
        Form::new(
            tr("Systemprompt ergänzen"),
            tr("Speichern"),
            "mutation($prompt:String!){saveShortChatSystemPrompt(prompt:$prompt)}",
            json!({}),
        )
        .multiline(
            "prompt",
            tr("Zusätzliche Anweisungen für Kurzchats"),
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

fn machine_grants() {
    load("{users{id username role}}", json!({}), |data| {
        let users: Vec<_> = rows(&data, "users")
            .iter()
            .filter(|u| u["role"] != "admin")
            .map(|u| (text(u, "username").to_owned(), u.clone()))
            .collect();
        if users.is_empty() {
            Form::new(tr("Maschinenfreigaben"),tr("Schließen"),"",json!({})).note("Administratoren können alle globalen Maschinen und Pools nutzen. Lege unter Benutzer ein weiteres Konto an.").save();
            return;
        }
        Form::new(tr("Maschinenfreigaben"), tr("Weiter"), "", json!({})).choose(
            tr("Benutzer"),
            users,
            grants,
        )
    })
}

pub(super) fn grants(user: Value) {
    let args = json!({"id":user["id"]});
    load(
        "query($id:String!){targets:executionTargets(globalOnly:true){id name kind} grants:targetGrants(userId:$id)}",
        args.clone(),
        move |data| {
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
            "mutation($id:String!,$targets:[String!]!){setTargetGrants(userId:$id,targets:$targets)}",args)
            .note(tr("Bestehende Arbeitsorte bleiben unverändert. Chats benötigen Maschinen mit verwalteter MicroVM."))
            .checks("targets",options,rows(&data,"grants")).save();
        },
    )
}

pub(super) fn short_chat_settings() {
    load(
        "{shortChatSettings{retentionDays vmLifetimeDays vmTarget} targets:conversationTargets(globalOnly:true){id name kind}}",
        json!({}),
        |data| {
            let settings = &data["shortChatSettings"];
            let mut choices = pick(&[
                (tr("Deaktiviert"), "disabled"),
                (tr("Zentrale (lokal)"), "local"),
            ]);
            choices.extend(targets(&data));
            let current = &settings["vmTarget"];
            if !text(settings, "vmTarget").is_empty()
                && !choices.iter().any(|(_, key)| key == current)
            {
                choices.push((
                    format!("{} · {}", text(settings, "vmTarget"), tr("Nicht verfügbar")),
                    current.clone(),
                ));
            }
            Form::new(crate::appearance::variant("Kurzchats konfigurieren","Configure chats"),tr("Speichern"),
                "mutation($input:ShortChatSettingsInput!){saveShortChatSettings(input:$input){vmTarget}}",json!({}))
                .select("input.vmTarget",tr("VM-Ziel für Kurzchats"),choices,current)
                .note(tr("Die MicroVM startet erst beim ersten Befehl."))
                .field("input.retentionDays",tr("Chat-Aufbewahrung (Tage)"),"days",&settings["retentionDays"].to_string())
                .note(tr("Angeheftete Chats bleiben erhalten. Jede Nachricht startet die Frist neu. Nach dem Lösen bleibt mindestens die halbe Frist."))
                .field("input.vmLifetimeDays",tr("VM-Lebensdauer (Tage)"),"days",&settings["vmLifetimeDays"].to_string())
                .note(tr("Nach Ablauf werden VMs und Arbeitsdateien gelöscht. Chat-Anhänge bleiben erhalten.")).save()
        },
    )
}

pub(super) fn web_search() {
    load(
        "{webSettings{provider parallelKeySet tinfoilKeySet}}",
        json!({}),
        |data| {
            Form::new(tr("Websuche konfigurieren"),tr("Speichern"),
            "mutation($provider:String!,$parallelKey:String,$tinfoilKey:String){saveWebSettings(provider:$provider,parallelKey:$parallelKey,tinfoilKey:$tinfoilKey){provider}}",json!({}))
            .search_service(&data["webSettings"], false)
            .save()
        },
    )
}
