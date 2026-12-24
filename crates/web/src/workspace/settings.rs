mod services;
use super::*;
use forms::{load, rows, text};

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

    pub(super) fn share(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        let id = agent.project_id.clone();
        load(
            "query($id:String!){projectMembers(projectId:$id){username name readOnly}}",
            json!({"id":id}),
            move |data| {
                let mut options = vec![("Mitglied hinzufügen".to_owned(), json!({}))];
                options.extend(rows(&data, "projectMembers").iter().map(|m| {
                    let mode = if m["readOnly"] == true {
                        "Lesen"
                    } else {
                        "Bearbeiten"
                    };
                    (format!("{} · {mode}", text(m, "username")), m.clone())
                }));
                Form::new("Zugehörige Unterhaltungen teilen","Weiter","",json!({})).choose("Mitglied",options,move|user|{
                let name=text(&user,"username");
                let mut form=Form::new("Zugriff auf alle zugehörigen Unterhaltungen","Speichern",
                    "mutation($id:String!,$username:String!,$add:Boolean!,$readOnly:Boolean!){setProjectMember(projectId:$id,username:$username,add:$add,readOnly:$readOnly)}",json!({"id":id,"username":name,"add":true}));
                if name.is_empty(){form=form.field("username","Benutzername","text","")}
                else{form=form.note(name).check("add","Zugriff beibehalten",true)}
                form.check("readOnly","Nur lesen",name.is_empty()||user["readOnly"]==true).save();
            })
            },
        )
    }
}

fn memory() {
    load(
        "{shortChatMemory{enabled revision entries{id text pending}}}",
        json!({}),
        |data| {
            let state = &data["shortChatMemory"];
            let revision = state["revision"].clone();
            let enabled = state["enabled"] == true;
            let mut choices = vec![
                (
                    "Erinnerung hinzufügen".to_string(),
                    json!({"action":"save"}),
                ),
                (
                    if enabled {
                        "Erinnerungen deaktivieren"
                    } else {
                        "Erinnerungen aktivieren"
                    }
                    .to_owned(),
                    json!({"action":if enabled{"disable"}else{"enable"}}),
                ),
            ];
            for entry in rows(state, "entries").iter().rev() {
                let label = if entry["pending"] == true {
                    "Vorschlag übernehmen"
                } else {
                    "Bearbeiten"
                };
                choices.push((
                    format!("{label} · {}", text(entry, "text")),
                    json!({"action":"save","id":entry["id"],"text":entry["text"]}),
                ));
                choices.push((
                    format!("Entfernen · {}", text(entry, "text")),
                    json!({"action":"delete","id":entry["id"],"text":entry["text"]}),
                ));
            }
            Form::new("Erinnerungen","Weiter","",json!({})).note("Aktivierte Erinnerungen werden an das Chatmodell gesendet. Vorschläge benötigen deine Bestätigung.")
            .choose("Aktion",choices,move|entry|{
                let args=json!({"revision":revision,"action":entry["action"],"id":entry["id"]});
                let content=text(&entry,"text");
                match text(&entry,"action"){
                    "save"=>Form::new("Erinnerung","Speichern",MEMORY,args).multiline("text","Text",content),
                    "delete"=>Form::new("Erinnerung löschen?","Löschen",MEMORY,args).note(content),
                    "disable"=>Form::new("Erinnerungen deaktivieren?","Deaktivieren",MEMORY,args),
                    _=>Form::new("Erinnerungen aktivieren?","Aktivieren",MEMORY,args),
                }.save()
            });
        },
    )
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
            Form::new("Benutzer", "Weiter", "", json!({})).choose("Konto", options, move |user| {
                let existing = user["id"].is_string();
                let mut form =
                    Form::new("Benutzerkonto", "Speichern", USERS, json!({"input":user}));
                if !existing {
                    form = form.field("input.username", "Benutzername", "text", "")
                } else {
                    form = form.note(text(&user, "username"))
                }
                if oidc && !existing {
                    form = form.field("oidcSubject", "OIDC Subject", "text", "")
                } else if !oidc {
                    form = form.field(
                        "password",
                        if existing {
                            "Neues Passwort (optional)"
                        } else {
                            "Passwort"
                        },
                        if existing {
                            "new-password?"
                        } else {
                            "new-password"
                        },
                        "",
                    );
                }
                if user["id"] != "initial-admin" {
                    form = form
                        .select(
                            "input.role",
                            "Rolle",
                            pick(&[("Benutzer", "user"), ("Administrator", "admin")]),
                            &user["role"],
                        )
                        .check("input.disabled", "Deaktiviert", user["disabled"] == true);
                }
                form.field("input.name", "Anzeigename", "text", text(&user, "name"))
                    .field(
                        "input.monthlyTokenLimit",
                        "Monatliches Tokenlimit",
                        "number",
                        &user["monthlyTokenLimit"].to_string(),
                    )
                    .field(
                        "input.monthlyCostLimit",
                        "Monatliches Kostenlimit",
                        "number",
                        &user["monthlyCostLimit"].to_string(),
                    )
                    .save()
            })
        },
    )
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

fn system_prompt() {
    load("{shortChatSystemPrompt}", json!({}), |data| {
        Form::new(
            "Anweisungen für reguläre Unterhaltungen",
            "Speichern",
            "mutation($prompt:String!){saveShortChatSystemPrompt(prompt:$prompt)}",
            json!({}),
        )
        .multiline(
            "prompt",
            "Zusätzlicher Systemprompt",
            text(&data, "shortChatSystemPrompt"),
        )
        .save()
    });
}

pub(super) fn targets(data: &Value) -> Vec<(String, Value)> {
    rows(data, "targets")
        .iter()
        .map(|target| {
            let kind = text(target, "kind");
            let label = if kind == "pool" { "Pool" } else { "Maschine" };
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
        Form::new("Maschinenfreigaben","Weiter","",json!({})).choose("Benutzer",users,|user|{
            let args=json!({"id":user["id"]});
            load("query($id:String!){targets:executionTargets(globalOnly:true){id name kind} grants:targetGrants(userId:$id)}",args.clone(),move |data|{
                let options=targets(&data);
                if options.is_empty(){
                    Form::new("Maschinenfreigaben","Schließen","",json!({})).note("Lege zuerst eine globale Maschine oder einen Pool an.").save();
                    return;
                }
                Form::new(&format!("Maschinen für {}",text(&user,"username")),"Speichern",
                    "mutation($id:String!,$targets:[String!]!){setTargetGrants(userId:$id,targets:$targets)}",args)
                    .note("Für Unterhaltungen sind nur Maschinen mit verwalteter MicroVM verfügbar.")
                    .checks("targets",options,rows(&data,"grants")).save();
            })
        })
    })
}

fn short_chat_settings() {
    load(
        "{shortChatSettings{retentionDays vmLifetimeDays vmTarget} targets:conversationTargets(globalOnly:true){id name kind}}",
        json!({}),
        |data| {
            let settings = &data["shortChatSettings"];
            let mut choices = pick(&[("Deaktiviert", "disabled"), ("Zentrale (lokal)", "local")]);
            choices.extend(targets(&data));
            Form::new("Unterhaltungen","Speichern","mutation($input:ShortChatSettingsInput!){saveShortChatSettings(input:$input){vmTarget}}",json!({}))
            .select("input.vmTarget","VM-Ziel",choices,&settings["vmTarget"])
            .field("input.retentionDays","Chat-Aufbewahrung (Tage)","number",&settings["retentionDays"].to_string())
            .field("input.vmLifetimeDays","VM-Lebensdauer (Tage)","number",&settings["vmLifetimeDays"].to_string())
            .note("Nach Ablauf werden die betroffenen Chats bzw. Arbeitsdateien gelöscht. Angeheftete Chats bleiben erhalten.").save()
        },
    )
}

fn web_search() {
    load(
        "{webSettings{provider parallelKeySet tinfoilKeySet}}",
        json!({}),
        |data| {
            let s = &data["webSettings"];
            let label = |name: &str, key: &str| {
                format!(
                    "{name} · {}",
                    if s[key] == true {
                        "hinterlegt"
                    } else {
                        "nicht hinterlegt"
                    }
                )
            };
            Form::new("Websuche","Speichern","mutation($provider:String!,$parallelKey:String,$tinfoilKey:String){saveWebSettings(provider:$provider,parallelKey:$parallelKey,tinfoilKey:$tinfoilKey){provider}}",json!({}))
            .select("provider","Suchdienst",pick(&[("Automatisch","auto"),("Parallel","parallel"),("Tinfoil","tinfoil")]),&s["provider"])
            .field("parallelKey",&label("Parallel","parallelKeySet"),"password?","")
            .field("tinfoilKey",&label("Tinfoil","tinfoilKeySet"),"password?","")
            .note("Leere Felder lassen bestehende Schlüssel unverändert.").save()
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
