use super::*;
use forms::append;

pub(super) fn open() {
    Form::new("Wissen und Dienste", "Weiter", "", json!({})).choose(
        "Bereich",
        pick(&[
            ("Systemanweisungen", "system"),
            ("Wissensbasis", "knowledge"),
            ("Dateifreigaben", "shares"),
            ("E-Mail", "mail"),
        ]),
        |action| match action.as_str() {
            Some("system") => system_prompt(),
            Some("knowledge") => documents(0),
            Some("shares") => shares(),
            Some("mail") => mail(),
            _ => {}
        },
    );
}

pub(in crate::workspace) fn documents(offset: usize) {
    const PAGE: usize = 25;
    load(
        "query($limit:Int!,$offset:Int!){shortChatDocuments(limit:$limit,offset:$offset){id name size}}",
        json!({"limit": PAGE+1,"offset":offset}),
        move |data| {
            let docs = rows(&data, "shortChatDocuments");
            let back = if docs.len() == 1 {
                offset.saturating_sub(PAGE)
            } else {
                offset
            };
            let mut form=Form::new(label("Wissensbasis","Knowledge base"),label("Schließen","Close"),"",json!({}))
                .note(label("PDFs mit Text, Markdown und Textdateien sind für alle Benutzer in regulären Chats durchsuchbar.",
                    "PDFs with text, Markdown and text files are searchable by all users in regular conversations."));
            if docs.is_empty() {
                form = form.note(label(
                    "Noch keine Nachschlagewerke",
                    "No reference documents yet",
                ));
            }
            for doc in docs.iter().take(PAGE) {
                let id = text(doc, "id").to_owned();
                if !valid_id(&id) {
                    continue;
                }
                let name = text(doc, "name").to_owned();
                let row = append(&form.controls, "div", "");
                row.set_class_name("document");
                let link = append(&row, "a", &name);
                link.set_attribute("href", &format!("/short-chat-knowledge/{id}"))
                    .unwrap();
                link.set_attribute("download", &name).unwrap();
                let kib = doc["size"].as_u64().unwrap_or_default().div_ceil(1024);
                append(&row, "small", &format!("{kib} KiB"));
                Form::button(&row, label("Entfernen", "Remove"), move || {
                    forms::close();
                    Form::new(
                        label("Nachschlagewerk entfernen", "Remove reference"),
                        label("Entfernen", "Remove"),
                        "mutation($id:String!){deleteShortChatDocument(id:$id)}",
                        json!({"id":id}),
                    )
                    .note(&name)
                    .on_dismiss(move || documents(offset))
                    .show(move |_| documents(back))
                })
            }
            if offset > 0 {
                form = form.secondary(label("Zurück", "Back"), move || documents(offset - PAGE));
            }
            if docs.len() > PAGE {
                form = form.secondary(label("Weiter", "Next"), move || documents(offset + PAGE));
            }
            form.upload(
                label(
                    "Datei zur Wissensbasis hinzufügen",
                    "Add file to knowledge base",
                ),
                "/short-chat-knowledge",
                ".pdf,.md,.markdown,.txt",
                || documents(0),
            )
        },
    )
}

fn credentials(form: Form, smtp: bool, stored: bool) -> Form {
    let (key, clear, label) = if smtp {
        ("smtpPassword", "clearSmtp", "SMTP-Passwort")
    } else {
        ("password", "clearPassword", "Passwort oder Token")
    };
    let form = form.field(key, label, "new-password?", "");
    if stored {
        form.check(clear, "Gespeicherten Zugang löschen", false)
    } else {
        form
    }
}

fn secrets(args: &mut Value) -> Result<(), String> {
    for (field, clear) in [("password", "clearPassword"), ("smtpPassword", "clearSmtp")] {
        if args[clear] == true {
            if args[field].is_string() {
                return Err(
                    "Entweder ein neues Passwort eingeben oder den gespeicherten Zugang löschen."
                        .into(),
                );
            }
            args[field] = json!("");
        }
    }
    Ok(())
}

fn mail() {
    const SAVE:&str="mutation($input:ShortChatEmailSettingsInput!,$password:String,$smtpPassword:String){
        saveShortChatEmailSettings(input:$input,password:$password,smtpPassword:$smtpPassword){enabled}}";
    load(
        "{shortChatEmailSettings{enabled protocol endpoint folder username passwordSet authService allowedDomains aliasesOnly aliases{address username} smtp smtpSecurity smtpUsername smtpPasswordSet from}}",
        json!({}),
        |data| {
            let s = &data["shortChatEmailSettings"];
            let aliases = rows(s, "aliases")
                .iter()
                .map(|a| format!("{} = {}", text(a, "address"), text(a, "username")))
                .collect::<Vec<_>>()
                .join("\n");
            let form= Form::new("E-Mail","Speichern",SAVE,json!({}))
            .check("input.enabled","Nachrichten abrufen und beantworten",s["enabled"]==true)
            .select("input.protocol","Abruf",pick(&[("IMAP","imap"),("POP3","pop3"),("JMAP","jmap")]),&s["protocol"])
            .field("input.endpoint","Posteingangsserver mit Port oder JMAP-URL","blank",text(s,"endpoint"))
            .field("input.folder","Ordner","blank",text(s,"folder"))
            .field("input.username","Benutzername","blank",text(s,"username"))
            .note("Leere Passwortfelder behalten den Zugang bei, solange Server und Konto unverändert bleiben.");
            let form=credentials(form,false,s["passwordSet"]==true)
            .note("Der Eingangsserver muss SPF und DKIM prüfen und gefälschte Prüfergebnisse entfernen.")
            .field("input.authService","Vertrauenswürdige Dienst-ID","blank",text(s,"authService"))
            .list("input.allowedDomains","Erlaubte Absenderdomains, durch Kommas getrennt",&s["allowedDomains"])
            .check("input.aliasesOnly","Nur zugeordnete Adressen zulassen",s["aliasesOnly"]==true)
            .multiline("mappings","Je Zeile eine Zuordnung wie name@example.org = benutzer",&aliases)
            .field("input.smtp","SMTP-Server mit Port","blank",text(s,"smtp"))
            .select("input.smtpSecurity","SMTP-Verschlüsselung",pick(&[("STARTTLS","starttls"),("TLS","tls")]),&s["smtpSecurity"])
            .field("input.smtpUsername","SMTP-Benutzername","blank",text(s,"smtpUsername"));
            credentials(form, true, s["smtpPasswordSet"] == true)
                .field(
                    "input.from",
                    "Absender für Antworten",
                    "blank",
                    text(s, "from"),
                )
                .prepare(|args| {
                    secrets(args)?;
                    let aliases = text(args, "mappings")
                        .lines()
                        .map(str::trim)
                        .filter(|line| !line.is_empty())
                        .map(|line| {
                            let (address, username) = line
                                .rsplit_once('=')
                                .ok_or("Bitte Adresse und Benutzernamen mit = trennen.")?;
                            Ok::<_, String>(
                                json!({"address":address.trim(),"username":username.trim()}),
                            )
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    args["input"]["aliases"] = Value::Array(aliases);
                    Ok(())
                })
                .save()
        },
    );
}

fn shares() {
    load(
        "{fileShares{id name protocol endpoint root username hostKeySha256 bypassVpn restricted userIds excludedUserIds} users{id username disabled}}",
        json!({}),
        |data| {
            let mut choices = vec![("Freigabe hinzufügen".to_owned(), json!({}))];
            choices.extend(
                rows(&data, "fileShares")
                    .iter()
                    .map(|s| (text(s, "name").to_owned(), s.clone())),
            );
            Form::new("Dateifreigaben", "Weiter", "", json!({})).choose(
                "Freigabe",
                choices,
                move |s| {
                    let users = rows(&data, "users").to_owned();
                    if s["id"].is_null() {
                        return share_form(&s, &users);
                    }
                    Form::new(text(&s, "name"), "Weiter", "", json!({})).choose(
                        "Aktion",
                        pick(&[("Bearbeiten oder testen", "edit"), ("Entfernen", "delete")]),
                        move |action| {
                            if action == "edit" {
                                share_form(&s, &users)
                            } else if action == "delete" {
                                Form::new(
                                    "Freigabe für alle entfernen?",
                                    "Entfernen",
                                    "mutation($id:String!){deleteFileShare(id:$id)}",
                                    json!({"id":s["id"]}),
                                )
                                .note(text(&s, "name"))
                                .save()
                            }
                        },
                    )
                },
            )
        },
    )
}

fn share_form(s: &Value, users: &[Value]) {
    const APPLY:&str="mutation($input:FileShareConfigInput!,$password:String,$userId:String,$test:Boolean!){
        saveFileShare(input:$input,password:$password) @skip(if:$test){id}
        checkFileShare(input:$input,password:$password,userId:$userId) @include(if:$test){entries}}";
    let form = Form::new("Dateifreigabe", "Ausführen", APPLY, json!({"input":s}))
        .field("input.name", "Name", "text", text(s, "name"))
        .select(
            "input.protocol",
            "Protokoll",
            pick(&[
                ("WebDAV", "webdav"),
                ("SMB", "smb"),
                ("SFTP", "sftp"),
                ("DomainShare", "domainshare"),
            ]),
            &s["protocol"],
        )
        .field(
            "input.endpoint",
            "Adresse mit Protokoll",
            "text",
            text(s, "endpoint"),
        )
        .field(
            "input.root",
            "Verzeichnis, etwa /home/{username}",
            "blank",
            text(s, "root"),
        )
        .field(
            "input.username",
            "Benutzername",
            "blank",
            text(s, "username"),
        )
        .field(
            "input.hostKeySha256",
            "SFTP-Fingerabdruck (SHA256)",
            "blank",
            text(s, "hostKeySha256"),
        )
        .note(
            "Bei gleicher Adresse und gleichem Protokoll bleibt ein leeres Passwort unverändert.",
        );
    let mut actions = vec![("Speichern".to_owned(), Value::Null)];
    actions.extend(users.iter().filter(|u| u["disabled"] != true).map(|u| {
        (
            format!("Nur testen als {}", text(u, "username")),
            u["id"].clone(),
        )
    }));
    let restricted = s["restricted"] == true;
    credentials(form, false, s["id"].is_string())
        .check(
            "input.bypassVpn",
            "Direkt verbinden, auch bei aktivem VPN",
            s["bypassVpn"] == true,
        )
        .select(
            "input.restricted",
            "Zugriff",
            [
                ("Nur ausgewählte Konten".to_owned(), json!(true)),
                (
                    "Alle außer den ausgewählten Konten".to_owned(),
                    json!(false),
                ),
            ],
            &s["restricted"],
        )
        .checks(
            "selected",
            users
                .iter()
                .map(|u| (text(u, "username").to_owned(), u["id"].clone())),
            rows(
                s,
                if restricted {
                    "userIds"
                } else {
                    "excludedUserIds"
                },
            ),
        )
        .select("userId", "Aktion", actions, &Value::Null)
        .prepare(|args| {
            secrets(args)?;
            args["test"] = json!(args["userId"].is_string());
            let (selected, other) = if args["input"]["restricted"] == true {
                ("userIds", "excludedUserIds")
            } else {
                ("excludedUserIds", "userIds")
            };
            args["input"][selected] = args["selected"].take();
            args["input"][other] = json!([]);
            Ok(())
        })
        .show(|data| {
            if let Some(count) = data["checkFileShare"]["entries"].as_u64() {
                Form::new("Verbindung geprüft", "Schließen", "", json!({}))
                    .note(&format!(
                        "{count} Einträge gefunden. Die Änderungen wurden nicht gespeichert."
                    ))
                    .save()
            }
        })
}
