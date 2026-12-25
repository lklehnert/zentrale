mod search;
mod services;
use super::*;
use crate::browser::label;
use forms::{load, rows, text};
pub(super) use services::documents;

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
            .child(section("Persönlich"))
            .child(button("Git-Identität", false, cx, Self::identity))
            .child(button("Erinnerungen", false, cx, |_| memory()))
            .child(button("SSH-Schlüssel", false, cx, |_| keys(true)))
            .child(button("Maschinen und Pools", false, cx, |this| {
                this.machines(true)
            }))
            .child(button("Meine Anbieter", false, cx, |this| {
                providers::list(text(&this.account, "id").to_owned())
            }))
            .when(admin, |d| {
                d.child(section("Administration"))
                    .child(button("Benutzer", false, cx, |_| users()))
                    .child(button("Globale SSH-Schlüssel", false, cx, |_| keys(false)))
                    .child(button("Globale Maschinen", false, cx, |this| {
                        this.machines(false)
                    }))
                    .child(button("Humanizer", false, cx, |_| models::humanizer()))
                    .child(button("Globale Anbieter", false, cx, |_| {
                        providers::list(String::new())
                    }))
                    .child(button("Private Chats", false, cx, |_| {
                        models::private_settings()
                    }))
                    .child(button("Modellfreigaben", false, cx, |_| models::releases()))
                    .child(button("Unterhaltungen", false, cx, |_| {
                        short_chat_settings()
                    }))
                    .child(button("Wissen und Dienste", false, cx, |_| {
                        services::open()
                    }))
                    .child(button("Websuche", false, cx, |_| web_search()))
                    .child(button("VPN", false, cx, |_| vpn()))
                    .child(button("Maschinenfreigaben", false, cx, |_| {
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
                return Form::new(
                    label("Erinnerungen", "Memories"),
                    label("Schließen", "Close"),
                    "",
                    json!({}),
                )
                .error(label("Konto nicht verfügbar.", "Account unavailable."))
                .save();
            };
            let enabled = state["enabled"] == true;
            let form=Form::new(label("Erinnerungen","Memories"),label("Erinnerungen verwenden","Use memories"),MEMORY,
            json!({"revision":revision,"action":if enabled {"disable"}else{"enable"}}))
            .note(label("Reguläre Chats senden aktive Erinnerungen an das gewählte Modell. Vorschläge musst du zuerst bestätigen. Private Chats verwenden keine Erinnerungen.",
            "Regular chats send active memories to the selected model. Suggestions need your approval. Private chats never use memories."))
            .secondary(label("Erinnerung hinzufügen","Add memory"),move||edit_memory(revision,&Value::Null,false));

            let entries = rows(state, "entries");
            if entries.is_empty() {
                forms::append(
                    &form.controls,
                    "p",
                    label("Noch keine Erinnerungen.", "No memories yet."),
                );
            }
            for entry in entries.iter().rev() {
                let row = forms::append(&form.controls, "article", "");
                if entry["pending"] == true {
                    forms::append(&row, "strong", label("Lernvorschlag", "Suggested lesson"));
                }
                forms::append(&row, "p", text(entry, "text"));
                for (name, delete) in [
                    (label("Bearbeiten", "Edit"), false),
                    (label("Löschen", "Delete"), true),
                ] {
                    let item = entry.clone();
                    Form::button(&row, name, move || {
                        forms::close();
                        edit_memory(revision, &item, delete)
                    })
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
        Form::new(
            label("Erinnerung löschen", "Delete memory"),
            label("Löschen", "Delete"),
            MEMORY,
            args,
        )
        .note(content)
    } else {
        let title = if entry.is_null() {
            label("Erinnerung hinzufügen", "Add memory")
        } else {
            label("Erinnerung bearbeiten", "Edit memory")
        };
        let action = if entry["pending"] == true {
            label("Übernehmen", "Accept")
        } else {
            label("Speichern", "Save")
        };
        let form = Form::new(title, action, MEMORY, args).multiline(
            "text",
            label("Erinnerung", "Memory"),
            content,
        );
        form.control::<web_sys::Element>("text")
            .set_attribute("required", "")
            .unwrap();
        form
    };
    form.on_dismiss(memory).show(|_| memory())
}

fn users() {
    load(
        "{status{oidc} users{id username name role disabled canCreateProjects monthlyCostLimit monthlyTokenLimit}}",
        json!({}),
        |data| {
            let oidc = data["status"]["oidc"] == true;
            let mut options = vec![(
                "Benutzer hinzufügen".to_owned(),
                json!({"role":"user","monthlyTokenLimit":0,"monthlyCostLimit":0}),
            )];
            options.extend(
                rows(&data, "users")
                    .iter()
                    .map(|u| (text(u, "username").to_owned(), u.clone())),
            );
            Form::new("Benutzer", "Weiter", "", json!({}))
                .choose("Konto", options, move |user| account(user, oidc))
        },
    )
}

pub(super) fn account(user: Value, oidc: bool) {
    let existing = !text(&user, "id").is_empty();
    let title = if existing {
        label("Benutzer bearbeiten", "Edit user")
    } else {
        label("Benutzer hinzufügen", "Add user")
    };
    let mut form = Form::new(
        title,
        label("Speichern", "Save"),
        USERS,
        json!({"input":user}),
    );
    if existing {
        form = form.note(text(&user, "username"));
    } else {
        form = form.field(
            "input.username",
            label("Benutzername", "Username"),
            "text",
            "",
        );
    }
    if oidc && !existing {
        form = form.field("oidcSubject", "OpenID Connect Subject (sub)", "text", "");
    } else if !oidc {
        let (title, kind) = if existing {
            (
                label("Neues Passwort (optional)", "New password (optional)"),
                "new-password?",
            )
        } else {
            (label("Passwort", "Password"), "new-password")
        };
        form = form.field("password", title, kind, "");
    }
    if user["id"] != "initial-admin" {
        form = form.select(
            "input.role",
            label("Rolle", "Role"),
            pick(&[(label("Benutzer", "User"), "user"), ("Admin", "admin")]),
            &user["role"],
        );
        if existing {
            form = form.check(
                "input.disabled",
                label("Konto deaktivieren", "Disable account"),
                user["disabled"] == true,
            );
        }
    }
    form.field(
        "input.name",
        label("Anzeigename", "Display name"),
        "blank",
        text(&user, "name"),
    )
    .check(
        "input.canCreateProjects",
        label("Darf Projekte erstellen", "Can create projects"),
        user["canCreateProjects"] == true,
    )
    .field(
        "input.monthlyTokenLimit",
        label("Tokens pro Monat", "Tokens per month"),
        "tokens",
        &user["monthlyTokenLimit"].to_string(),
    )
    .field(
        "input.monthlyCostLimit",
        label("USD pro Monat", "USD per month"),
        "cost",
        &user["monthlyCostLimit"].to_string(),
    )
    .note(label("0 bedeutet kein Limit.", "0 means no limit."))
    .save()
}

fn keys(personal: bool) {
    load(
        "query($personal:Boolean!){sshKeys(personal:$personal){id name publicKey fingerprint canDelete}}",
        json!({"personal":personal}),
        move |data| {
            let mut options = vec![("Neuen Schlüssel erzeugen".to_string(), json!({}))];
            options.extend(rows(&data, "sshKeys").iter().map(|k| {
                (
                    format!("{} · {}", text(k, "name"), text(k, "fingerprint")),
                    k.clone(),
                )
            }));
            Form::new("SSH-Schlüssel","Weiter","",json!({})).choose("Schlüssel",options,move|key|{
            if !key["id"].is_number(){
                Form::new("SSH-Schlüssel erzeugen","Erzeugen","mutation($personal:Boolean!,$compatibility:Boolean!){generateSSHKey(personal:$personal,compatibility:$compatibility){publicKey}}",json!({"personal":personal}))
                    .check("compatibility","Kompatibilitätsmodus",false).show(|data|Form::new("Öffentlicher Schlüssel","Schließen","",json!({})).note(text(&data["generateSSHKey"],"publicKey")).save());
                return
            }
            let args=json!({"id":key["id"]});
            let mut options=vec![("Umbenennen".to_owned(),json!("rename"))];
            if key["canDelete"]==true{options.push(("Löschen".to_owned(),json!("delete")))}
            Form::new("Öffentlicher Schlüssel","Weiter","",json!({})).note(text(&key,"publicKey")).choose("Aktion",options,move|op|{
                if op=="delete"{
                    Form::new("Schlüssel löschen?","Endgültig löschen","mutation($id:Int!){deleteSSHKey(id:$id)}",args.clone()).note(text(&key,"fingerprint")).save()
                }else{
                    Form::new("Schlüssel umbenennen","Speichern","mutation($id:Int!,$name:String!){renameSSHKey(id:$id,name:$name)}",args.clone()).field("name","Name","text",text(&key,"name")).save()
                }
            })
        })
        },
    )
}

pub(super) fn system_prompt() {
    load("{shortChatSystemPrompt}", json!({}), |data| {
        Form::new(
            label("Systemprompt ergänzen", "Extend system prompt"),
            label("Speichern", "Save"),
            "mutation($prompt:String!){saveShortChatSystemPrompt(prompt:$prompt)}",
            json!({}),
        )
        .multiline(
            "prompt",
            label(
                "Zusätzliche Anweisungen für Kurzchats",
                "Additional instructions for chats",
            ),
            text(&data, "shortChatSystemPrompt"),
        )
        .note(label(
            "Diese Anweisungen gelten für alle regulären Unterhaltungen.",
            "These instructions apply to all regular conversations.",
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
                label("Maschine", "Machine")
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
            Form::new("Maschinenfreigaben","Schließen","",json!({})).note("Administratoren können alle globalen Maschinen und Pools nutzen. Lege unter Benutzer ein weiteres Konto an.").save();
            return;
        }
        Form::new("Maschinenfreigaben", "Weiter", "", json!({})).choose("Benutzer", users, grants)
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
                label("Maschinenfreigaben", "Machine access"),
                text(&user, "username")
            );
            if options.is_empty() {
                Form::new(&title, label("Schließen", "Close"), "", json!({}))
                    .note(label(
                        "Keine Maschinen oder Pools eingerichtet.",
                        "No machines or pools configured.",
                    ))
                    .save();
                return;
            }
            Form::new(&title,label("Speichern","Save"),
            "mutation($id:String!,$targets:[String!]!){setTargetGrants(userId:$id,targets:$targets)}",args)
            .note(label("Bestehende Arbeitsorte bleiben unverändert. Chats benötigen Maschinen mit verwalteter MicroVM.",
                        "Existing locations stay unchanged. Chats require machines with a managed microVM."))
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
                (label("Deaktiviert", "Disabled"), "disabled"),
                (label("Zentrale (lokal)", "Zentrale (local)"), "local"),
            ]);
            choices.extend(targets(&data));
            let current = &settings["vmTarget"];
            if !text(settings, "vmTarget").is_empty()
                && !choices.iter().any(|(_, key)| key == current)
            {
                choices.push((
                    format!(
                        "{} · {}",
                        text(settings, "vmTarget"),
                        label("Nicht verfügbar", "Unavailable")
                    ),
                    current.clone(),
                ));
            }
            Form::new(label("Kurzchats konfigurieren","Configure chats"),label("Speichern","Save"),
                "mutation($input:ShortChatSettingsInput!){saveShortChatSettings(input:$input){vmTarget}}",json!({}))
                .select("input.vmTarget",label("VM-Ziel für Kurzchats","VM target for chats"),choices,current)
                .note(label("Die MicroVM startet erst beim ersten Befehl.","The microVM starts on the first command."))
                .field("input.retentionDays",label("Chat-Aufbewahrung (Tage)","Chat retention (days)"),"days",&settings["retentionDays"].to_string())
                .note(label("Angeheftete Chats bleiben erhalten. Jede Nachricht startet die Frist neu. Nach dem Lösen bleibt mindestens die halbe Frist.",
                            "Pinned chats are kept. Each message restarts the period. At least half the period remains after unpinning."))
                .field("input.vmLifetimeDays",label("VM-Lebensdauer (Tage)","VM lifetime (days)"),"days",&settings["vmLifetimeDays"].to_string())
                .note(label("Nach Ablauf werden VMs und Arbeitsdateien gelöscht. Chat-Anhänge bleiben erhalten.",
                            "VMs and working files are deleted on expiry. Chat attachments are kept.")).save()
        },
    )
}

pub(super) fn web_search() {
    load(
        "{webSettings{provider parallelKeySet tinfoilKeySet}}",
        json!({}),
        |data| {
            Form::new(label("Websuche konfigurieren","Configure web search"),label("Speichern","Save"),
            "mutation($provider:String!,$parallelKey:String,$tinfoilKey:String){saveWebSettings(provider:$provider,parallelKey:$parallelKey,tinfoilKey:$tinfoilKey){provider}}",json!({}))
            .search_service(&data["webSettings"], false)
            .save()
        },
    )
}

fn vpn() {
    const CHANGE: &str = "mutation($action:String!,$profile:String){configureVpn(action:$action,profile:$profile){state endpoint}}";
    load(
        "{vpnSettings{available configured enabled endpoint addresses dns lastHandshake state}}",
        json!({}),
        |data| {
            let s = &data["vpnSettings"];
            let summary = ["state", "endpoint", "addresses", "dns", "lastHandshake"]
                .iter()
                .map(|key| text(s, key))
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            let mut options = pick(&[("Profil importieren", "probe")]);
            if s["enabled"] == true {
                options = pick(&[("Deaktivieren", "disable")])
            } else if s["configured"] == true {
                options.extend(pick(&[
                    ("Aktivieren", "enable"),
                    ("Profil löschen", "delete"),
                ]))
            }
            if s["available"] != true {
                Form::new("VPN", "Schließen", "", json!({}))
                    .note("VPN ist auf diesem Server nicht verfügbar.")
                    .note(&summary)
                    .save();
                return;
            }
            Form::new("VPN", "Weiter", "", json!({}))
                .note(&summary)
                .choose("Aktion", options, |action| {
                    if action == "probe" {
                        Form::new(
                            "WireGuard-Profil prüfen",
                            "Prüfen",
                            "",
                            json!({"action":"probe"}),
                        )
                        .multiline("profile", "WireGuard-Profil", "")
                        .show(|args| {
                            load(CHANGE, args.clone(), move |data| {
                                Form::new(
                                    "Verbindung geprüft",
                                    "Bestätigen",
                                    CHANGE,
                                    json!({"profile":args["profile"]}),
                                )
                                .note(text(&data["configureVpn"], "endpoint"))
                                .select(
                                    "action",
                                    "Profil",
                                    pick(&[
                                        ("Nur speichern", "save"),
                                        ("Speichern und aktivieren", "enable"),
                                    ]),
                                    &json!("save"),
                                )
                                .save()
                            });
                        });
                    } else {
                        let title = if action == "delete" {
                            "VPN-Profil löschen?"
                        } else if action == "enable" {
                            "VPN aktivieren?"
                        } else {
                            "VPN deaktivieren?"
                        };
                        Form::new(title, "Bestätigen", CHANGE, json!({"action":action}))
                            .note("Diese Änderung betrifft die gesamte Instanz.")
                            .save()
                    }
                });
        },
    )
}
