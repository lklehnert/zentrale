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
                });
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
    let (key, clear, title) = if smtp {
        (
            "smtpPassword",
            "clearSmtp",
            label("SMTP-Passwort", "SMTP password"),
        )
    } else {
        (
            "password",
            "clearPassword",
            label("Passwort oder Token", "Password or token"),
        )
    };
    let form = form.field(key, title, "new-password?", "");
    if stored {
        form.check(
            clear,
            label("Gespeicherten Zugang löschen", "Clear saved credentials"),
            false,
        )
    } else {
        form
    }
}

pub(super) fn secrets(args: &mut Value) -> Result<(), String> {
    for (field, clear) in [("password", "clearPassword"), ("smtpPassword", "clearSmtp")] {
        if args[clear] == true {
            if args[field].is_string() {
                return Err(label(
                    "Entweder ein neues Passwort eingeben oder den gespeicherten Zugang löschen.",
                    "Enter a new password or clear the saved one.",
                )
                .into());
            }
            args[field] = json!("");
        }
    }
    Ok(())
}

pub(in crate::workspace) fn mail() {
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
            let form= Form::new(label("E-Mail","Email"),label("Speichern","Save"),SAVE,json!({}))
            .note(label("Zugelassene Absender erhalten Antworten und bereitgestellte Dateien per E-Mail.","Approved senders receive replies and delivered files by email."))
            .check("input.enabled",label("Nachrichten abrufen und beantworten","Fetch and reply to mail"),s["enabled"]==true)
            .select("input.protocol",label("Abruf","Protocol"),pick(&[("IMAP","imap"),("POP3","pop3"),("JMAP","jmap")]),&s["protocol"])
            .field("input.endpoint",label("Posteingangsserver mit Port oder JMAP-URL","Incoming server with port or JMAP URL"),"blank",text(s,"endpoint"))
            .field("input.folder",label("Ordner","Folder"),"blank",text(s,"folder"))
            .field("input.username",label("Benutzername, für ein JMAP-Bearer-Token leer lassen","Username, leave blank for a JMAP bearer token"),"blank",text(s,"username"))
            .note(label("Leere Passwortfelder behalten den Zugang bei, solange Server und Konto unverändert bleiben.","Leave passwords blank to reuse credentials for the same server and account."));
            let form=credentials(form,false,s["passwordSet"]==true)
            .note(label("Der Eingangsserver muss SPF und DKIM prüfen und gefälschte Prüfergebnisse entfernen.","The mail server must verify SPF and DKIM and remove forged authentication results."))
            .field("input.authService",label("Vertrauenswürdige Dienst-ID","Trusted authentication service ID"),"blank",text(s,"authService"))
            .list("input.allowedDomains",label("Erlaubte Absenderdomains, durch Kommas getrennt","Allowed sender domains, separated by commas"),&s["allowedDomains"])
            .note(label("Nur exakte Domänen zulassen. Der Mailanbieter muss die Absenderidentität prüfen. Ohne Zuordnung gilt der Teil vor @ als Benutzername.","Use exact domains. The mail provider must enforce sender identity. Unmapped addresses use the part before @ as the username."))
            .check("input.aliasesOnly",label("Nur zugeordnete Adressen zulassen","Require explicitly mapped senders"),s["aliasesOnly"]==true)
            .multiline("mappings",label("Je Zeile eine Zuordnung wie name@example.org = benutzer","One mapping per line, e.g. name@example.org = user"),&aliases)
            .field("input.smtp",label("SMTP-Server mit Port","SMTP server with port"),"blank",text(s,"smtp"))
            .select("input.smtpSecurity",label("SMTP-Verschlüsselung","SMTP encryption"),pick(&[("STARTTLS","starttls"),("TLS","tls")]),&s["smtpSecurity"])
            .field("input.smtpUsername",label("SMTP-Benutzername","SMTP username"),"blank",text(s,"smtpUsername"));
            credentials(form, true, s["smtpPasswordSet"] == true)
                .field(
                    "input.from",
                    label("Absender für Antworten", "Reply sender address"),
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
                            let (address, username) = line.rsplit_once('=').ok_or(label(
                                "Bitte Adresse und Benutzernamen mit = trennen.",
                                "Separate the address and username with =.",
                            ))?;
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
