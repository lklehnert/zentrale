use super::*;
use crate::browser::post;
use forms::{Submitted, append};
use web_sys::{HtmlButtonElement, HtmlElement, HtmlInputElement, HtmlSelectElement};

const SAVE: &str = "mutation($input:FileShareConfigInput!,$password:String){saveFileShare(input:$input,password:$password){id}}";
const TEST: &str = "mutation($input:FileShareConfigInput!,$password:String,$userId:String){checkFileShare(input:$input,password:$password,userId:$userId){entries}}";

fn access(share: &Value) -> &'static str {
    if share["restricted"] == true || share["id"].is_null() {
        "selected"
    } else if rows(share, "excludedUserIds").is_empty() {
        "all"
    } else {
        "except"
    }
}

fn scope(key: &str) -> &'static str {
    match key {
        "selected" => label("Ausgewählte Benutzer", "Selected users"),
        "except" => label(
            "Alle außer ausgewählten Benutzern",
            "Everyone except selected users",
        ),
        _ => label("Alle Benutzer", "All users"),
    }
}

pub(in crate::workspace) fn shares() {
    load(
        "{fileShares{id name protocol endpoint root username hostKeySha256 bypassVpn restricted userIds excludedUserIds} users{id name username disabled}}",
        json!({}),
        list,
    );
}

fn list(data: Value) {
    let users = Rc::new(rows(&data, "users").to_owned());
    let add = users.clone();
    let form = Form::new(
        label("Dateifreigaben", "File shares"),
        label("Fertig", "Done"),
        "",
        json!({}),
    )
    .note(label(
        "Reguläre Chats können die Freigaben ohne VM durchsuchen und lesen.",
        "Regular chats can search and read shares without starting a VM.",
    ))
    .secondary(label("Freigabe hinzufügen", "Add share"), move || {
        editor(&Value::Null, &add)
    });
    for share in rows(&data, "fileShares") {
        let row = append(&form.controls, "div", "");
        row.set_class_name("actions");
        let s = share.clone();
        let target = users.clone();
        let title = format!(
            "{} · {} · {}",
            text(share, "name"),
            text(share, "protocol"),
            scope(access(share))
        );
        Form::button(&row, &title, move || {
            forms::close();
            editor(&s, &target)
        });
        let s = share.clone();
        Form::button(&row, label("Entfernen", "Remove"), move || {
            forms::close();
            Form::new(
                label("Freigabe für alle entfernen?", "Remove share for everyone?"),
                label("Entfernen", "Remove"),
                "mutation($id:String!){deleteFileShare(id:$id)}",
                json!({"id":s["id"]}),
            )
            .note(text(&s, "name"))
            .on_dismiss(shares)
            .show(|_| shares())
        });
    }
    form.save()
}

fn account(u: &Value) -> (String, Value) {
    let user = text(u, "username");
    let name = text(u, "name");
    let name = if name.is_empty() || name == user {
        user.to_owned()
    } else {
        format!("{name} ({user})")
    };
    (name, u["id"].clone())
}

fn editor(s: &Value, users: &[Value]) {
    let mode = access(s);
    let modes = ["selected", "except", "all"];
    let methods = [
        ("WebDAV", "webdav"),
        ("SMB", "smb"),
        ("SFTP", "sftp"),
        ("DomainShare", "domainshare"),
    ];
    let form = Form::new(
        label("Dateifreigabe", "File share"),
        label("Speichern", "Save"),
        SAVE,
        json!({"input":{"id":text(s,"id")}}),
    )
    .field("input.name", "Name", "text", text(s, "name"))
    .select(
        "input.protocol",
        label("Protokoll", "Protocol"),
        pick(&methods),
        &s["protocol"],
    )
    .field(
        "input.endpoint",
        label("Adresse", "Address"),
        "text",
        text(s, "endpoint"),
    )
    .field(
        "input.root",
        label(
            "Verzeichnis, etwa /home/{username}",
            "Directory, e.g. /home/{username}",
        ),
        "blank",
        text(s, "root"),
    )
    .field(
        "input.username",
        label("Benutzername", "Username"),
        "blank",
        text(s, "username"),
    )
    .field(
        "input.hostKeySha256",
        label("SSH-Fingerabdruck (SHA256)", "SSH fingerprint (SHA256)"),
        "blank",
        text(s, "hostKeySha256"),
    )
    .field(
        "password",
        label("Passwort oder Agenten-Token", "Password or agent token"),
        "new-password?",
        "",
    )
    .note(label(
        "Bei gleicher Adresse und gleichem Protokoll bleibt ein leeres Passwort unverändert.",
        "Leave the password empty to keep it for the same address and protocol.",
    ));
    let hint: HtmlElement = append(
        &form.controls,
        "p",
        label(
            "DomainShare prüft bei jedem Zugriff das gleichnamige AD-Konto.",
            "DomainShare checks the matching AD account on every request.",
        ),
    )
    .unchecked_into();
    let form = if s["id"].is_string() {
        form.check(
            "clearPassword",
            label("Gespeicherten Zugang löschen", "Clear saved credentials"),
            false,
        )
    } else {
        form
    };
    let form = form
        .check(
            "input.bypassVpn",
            label(
                "Diese Freigabe direkt ohne VPN erreichen (inklusive DNS)",
                "Connect directly without the VPN, including DNS",
            ),
            s["bypassVpn"] == true,
        )
        .select(
            "mode",
            label("Verfügbar für", "Available to"),
            modes.map(|key| (scope(key).to_owned(), json!(key))),
            &json!(mode),
        )
        .checks(
            "selected",
            users.iter().map(account),
            rows(
                s,
                if mode == "selected" {
                    "userIds"
                } else {
                    "excludedUserIds"
                },
            ),
        );

    let target: HtmlSelectElement = append(
        &append(
            &form.controls,
            "label",
            label("Verbindung prüfen als", "Test connection as"),
        ),
        "select",
        "",
    )
    .unchecked_into();
    let check = Form::action(
        &form.controls,
        label("Verbindung prüfen", "Test connection"),
        "test",
    );
    let save: HtmlButtonElement = forms::element("apply").unchecked_into();
    let selected: HtmlSelectElement = form.control("mode");
    let protocol: HtmlSelectElement = form.control("input.protocol");
    let host: HtmlInputElement = form.control("input.endpoint");
    let pin: HtmlInputElement = form.control("input.hostKeySha256");
    let secret: HtmlInputElement = form.control("password");
    let path: HtmlInputElement = form.control("input.root");
    let login: HtmlInputElement = form.control("input.username");
    let old = (
        text(s, "protocol").to_owned(),
        text(s, "endpoint").to_owned(),
    );
    let accounts: Vec<_> = users
        .iter()
        .enumerate()
        .map(|(index, user)| {
            let control: HtmlInputElement = form
                .controls
                .query_selector(&format!("[name=selected][value='{index}']"))
                .unwrap()
                .unwrap()
                .unchecked_into();
            (control, account(user), user["disabled"] == true)
        })
        .collect();
    let test_as = target.clone();
    let refresh = move |changed: &str| {
        forms::clear_feedback();
        let mode = modes[selected.selected_index() as usize];
        let method = methods[protocol.selected_index() as usize].1;
        let domain = method == "domainshare";
        hint.set_hidden(!domain);
        for (field, hidden) in [(&path, domain), (&login, domain), (&pin, method != "sftp")] {
            field
                .parent_element()
                .unwrap()
                .unchecked_into::<HtmlElement>()
                .set_hidden(hidden);
            field.set_disabled(hidden);
        }
        pin.set_required(method == "sftp");
        if changed == "input.protocol" || changed == "input.endpoint" {
            secret.set_value("")
        }
        secret.set_required(domain && (old.0 != method || old.1 != host.value()));
        let previous = target.value();
        target.set_text_content(None);
        let all = mode == "all";
        if all {
            append(
                &target,
                "option",
                label("Angemeldeter Benutzer", "Signed-in user"),
            )
            .set_attribute("value", "")
            .unwrap()
        }
        let mut count = 0;
        for (item, (name, id), disabled) in &accounts {
            if changed == "mode" {
                item.set_checked(false)
            }
            item.parent_element()
                .unwrap()
                .unchecked_into::<HtmlElement>()
                .set_hidden(all);
            let chosen = item.checked();
            if chosen {
                count += 1;
            }
            if !disabled && (all || chosen == (mode == "selected")) {
                let id = id.as_str().unwrap_or_default();
                let option = append(&target, "option", name);
                option.set_attribute("value", id).unwrap();
                if previous == id {
                    option.set_attribute("selected", "").unwrap()
                }
            }
        }
        save.set_disabled(mode == "selected" && count == 0);
        check.set_disabled(target.selected_index() < 0);
        target
            .parent_element()
            .unwrap()
            .unchecked_into::<HtmlElement>()
            .set_hidden(all && !domain && !path.value().contains("{username}"));
    };
    let refresh = Rc::new(refresh);
    let listen = refresh.clone();
    let change = Closure::<dyn Fn(web_sys::Event)>::new(move |event: web_sys::Event| {
        let name = event
            .target()
            .and_then(|e| e.dyn_into::<web_sys::Element>().ok())
            .and_then(|e| e.get_attribute("name"))
            .unwrap_or_default();
        listen(&name)
    });
    form.controls
        .unchecked_ref::<HtmlElement>()
        .set_oninput(Some(change.into_js_value().unchecked_ref()));
    form.on_dismiss(shares).execute(
        move |mut args, action| {
            let user = test_as.value();
            async move {
                super::services::secrets(&mut args)?;
                let mode = args["mode"].take();
                let selected = args["selected"].take();
                args["input"]["restricted"] = json!(mode == "selected");
                for (key, scope) in [("userIds", "selected"), ("excludedUserIds", "except")] {
                    args["input"][key] = if mode == scope {
                        selected.clone()
                    } else {
                        json!([])
                    };
                }
                if action == "test" {
                    if !user.is_empty() {
                        args["userId"] = json!(user);
                    }
                    let data = post(TEST, args).await?;
                    let count = data["checkFileShare"]["entries"]
                        .as_u64()
                        .ok_or("Missing file share result")?;
                    return Ok(Submitted::Status(if count == 0 {
                        label(
                            "Verbindung OK. Für diesen Benutzer sind keine Einträge sichtbar.",
                            "Connection OK. No entries are visible to this user.",
                        )
                        .into()
                    } else {
                        format!(
                            "{} · {count}",
                            label(
                                "Verbindung OK. Sichtbare Einträge",
                                "Connection OK. Visible entries"
                            )
                        )
                    }));
                }
                post(SAVE, args).await.map(Submitted::Finish)
            }
        },
        |_| shares(),
    );
    refresh("");
}
