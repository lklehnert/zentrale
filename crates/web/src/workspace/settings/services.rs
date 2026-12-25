use super::*;
use forms::append;

pub(super) fn open() {
    Form::new(tr("Wissen und Dienste"), tr("Weiter"), "", json!({})).choose(
        tr("Bereich"),
        pick(&[
            (tr("Systemanweisungen"), "system"),
            (tr("Wissensbasis"), "knowledge"),
            (tr("Dateifreigaben"), "shares"),
            (tr("E-Mail"), "mail"),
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
            let mut form=Form::new(tr("Wissensbasis"),tr("Schließen"),"",json!({}))
                .note(tr("PDFs mit Text, Markdown und Textdateien sind für alle Benutzer in regulären Chats durchsuchbar."));
            if docs.is_empty() {
                form = form.note(tr("Noch keine Nachschlagewerke"));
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
                Form::button(&row, tr("Entfernen"), move || {
                    forms::close();
                    Form::new(
                        tr("Nachschlagewerk entfernen"),
                        tr("Entfernen"),
                        "mutation($id:String!){deleteShortChatDocument(id:$id)}",
                        json!({"id":id}),
                    )
                    .note(&name)
                    .on_dismiss(move || documents(offset))
                    .show(move |_| documents(back))
                });
            }
            if offset > 0 {
                form = form.secondary(tr("Zurück"), move || documents(offset - PAGE));
            }
            if docs.len() > PAGE {
                form = form.secondary(crate::appearance::variant("Weiter", "Next"), move || {
                    documents(offset + PAGE)
                });
            }
            form.upload(
                tr("Datei zur Wissensbasis hinzufügen"),
                "/short-chat-knowledge",
                ".pdf,.md,.markdown,.txt",
                || documents(0),
            )
        },
    )
}

fn credentials(form: Form, smtp: bool, stored: bool) -> Form {
    let (key, clear, title) = if smtp {
        ("smtpPassword", "clearSmtp", tr("SMTP-Passwort"))
    } else {
        ("password", "clearPassword", tr("Passwort oder Token"))
    };
    let form = form.field(key, title, "new-password?", "");
    if stored {
        form.check(clear, tr("Gespeicherten Zugang löschen"), false)
    } else {
        form
    }
}

pub(super) fn secrets(args: &mut Value) -> Result<(), String> {
    for (field, clear) in [("password", "clearPassword"), ("smtpPassword", "clearSmtp")] {
        if args[clear] == true {
            if args[field].is_string() {
                return Err(tr(
                    "Entweder ein neues Passwort eingeben oder den gespeicherten Zugang löschen.",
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
            let form= Form::new(tr("E-Mail"),tr("Speichern"),SAVE,json!({}))
            .note(tr("Zugelassene Absender erhalten Antworten und bereitgestellte Dateien per E-Mail."))
            .check("input.enabled",tr("Nachrichten abrufen und beantworten"),s["enabled"]==true)
            .select("input.protocol",tr("Abruf"),pick(&[("IMAP","imap"),("POP3","pop3"),("JMAP","jmap")]),&s["protocol"])
            .field("input.endpoint",tr("Posteingangsserver mit Port oder JMAP-URL"),"blank",text(s,"endpoint"))
            .field("input.folder",tr("Ordner"),"blank",text(s,"folder"))
            .field("input.username",tr("Benutzername, für ein JMAP-Bearer-Token leer lassen"),"blank",text(s,"username"))
            .note(tr("Leere Passwortfelder behalten den Zugang bei, solange Server und Konto unverändert bleiben."));
            let form=credentials(form,false,s["passwordSet"]==true)
            .note(tr("Der Eingangsserver muss SPF und DKIM prüfen und gefälschte Prüfergebnisse entfernen."))
            .field("input.authService",tr("Vertrauenswürdige Dienst-ID"),"blank",text(s,"authService"))
            .list("input.allowedDomains",tr("Erlaubte Absenderdomains, durch Kommas getrennt"),&s["allowedDomains"])
            .note(tr("Nur exakte Domänen zulassen. Der Mailanbieter muss die Absenderidentität prüfen. Ohne Zuordnung gilt der Teil vor @ als Benutzername."))
            .check("input.aliasesOnly",tr("Nur zugeordnete Adressen zulassen"),s["aliasesOnly"]==true)
            .multiline("mappings",tr("Je Zeile eine Zuordnung wie name@example.org = benutzer"),&aliases)
            .field("input.smtp",tr("SMTP-Server mit Port"),"blank",text(s,"smtp"))
            .select("input.smtpSecurity",tr("SMTP-Verschlüsselung"),pick(&[("STARTTLS","starttls"),("TLS","tls")]),&s["smtpSecurity"])
            .field("input.smtpUsername",tr("SMTP-Benutzername"),"blank",text(s,"smtpUsername"));
            credentials(form, true, s["smtpPasswordSet"] == true)
                .field(
                    "input.from",
                    tr("Absender für Antworten"),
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
                                .ok_or(tr("Bitte Adresse und Benutzernamen mit = trennen."))?;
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
