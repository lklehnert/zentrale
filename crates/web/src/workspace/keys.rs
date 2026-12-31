//! Public key descriptions and operations for personal and global keyrings.
use super::*;
use crate::browser::post;
use forms::{append, element, rows, text};
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlButtonElement, HtmlSelectElement};

pub(super) const TRUST: &str = "trustHostKey";
pub(super) const GENERATE: &str = "generateSSHKey";

pub(super) fn describe(data: &Value, hosts: bool) -> Vec<Value> {
    rows(data, if hosts { "trustedKeys" } else { "sshKeys" })
        .iter()
        .map(|key| describe_key(data, key, hosts))
        .collect()
}

fn describe_key(data: &Value, key: &Value, hosts: bool) -> Value {
    let uses = rows(key, "usages");
    let find = |kind: &str| uses.iter().find(|u| u["kind"] == kind);
    let repo = find("repository");
    let pool = find("pool");
    let algorithm = match text(key, "publicKey")
        .split_whitespace()
        .nth(usize::from(hosts))
    {
        Some("ssh-mldsa44-ed25519") => "ML-DSA-44 + Ed25519",
        Some("ssh-ed25519") => "Ed25519",
        Some(a) if a.starts_with("ecdsa-") => "ECDSA",
        Some(a) => a,
        None => "SSH",
    };
    let name = if hosts {
        text(key, "name").to_owned()
    } else {
        [key]
            .into_iter()
            .chain(repo)
            .chain(pool)
            .map(|k| text(k, "name"))
            .find(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                format!(
                    "{} {}",
                    crate::appearance::variant("Schlüssel", "Key"),
                    key["id"]
                )
            })
    };
    let mut names = Vec::new();
    for used in uses {
        let name = if repo.is_some() {
            let id = text(used, "projectId");
            rows(data, "projects")
                .iter()
                .find(|p| p["id"] == id)
                .map_or(id, |p| text(p, "name"))
        } else {
            text(used, "name")
        };
        if !name.is_empty() && !names.contains(&name) {
            names.push(name)
        }
    }
    let usage = if hosts {
        String::new()
    } else if !names.is_empty() {
        let label = if repo.is_some() {
            tr("Projekte:")
        } else {
            tr("Verwendet von")
        };
        format!("{label} {}", names.join(", "))
    } else if repo.is_some() {
        tr("Das Repository ist weiterhin verbunden.").into()
    } else {
        tr("Nicht verwendet").into()
    };
    let mut badges = vec![algorithm];
    if repo.is_some() {
        badges.push("Deploy-Key")
    }
    if pool.is_some() {
        badges.push(tr("Pool-Schlüssel"))
    }
    let mut actions = vec![];
    if hosts {
        actions.push(("distrust", tr("Vertrauen entziehen"), true));
    } else {
        actions.push(("rename", tr("Umbenennen"), true));
        if key["canRevoke"] == true {
            actions.push((
                "revoke",
                tr("Repo-Zugriff widerrufen und Schlüssel löschen"),
                true,
            ));
        }
        actions.push(("delete", tr("Entfernen"), key["canDelete"] == true));
    }
    json!({"id":key["id"],"fingerprint":key["fingerprint"],"publicKey":key["publicKey"],"name":name,
               "badges":badges,"usage":usage,"actions":actions})
}

pub(super) fn generate(personal: bool, compatibility: bool) {
    Form::new(
        tr("SSH-Schlüssel erzeugen"),
        tr("Erzeugen"),
        GENERATE,
        json!({"personal":personal,"compatibility":compatibility}),
    )
    .note(if compatibility {
        "ECDSA P-521"
    } else {
        "ML-DSA-44 + Ed25519"
    })
    .show(move |data| public(&data["generateSSHKey"], personal).save());
}

pub(super) fn public(key: &Value, personal: bool) -> Form {
    let title = tr("Öffentlicher Schlüssel");
    let value = text(key, "publicKey");
    let mut form = Form::new(title, tr("Schließen"), "", json!({})).readonly(title, value);
    forms::copy(&form.controls, tr("Öffentlichen Schlüssel kopieren"), value);
    for caption in [
        text(key, "name"),
        text(key, "fingerprint"),
        text(key, "usage"),
    ] {
        if !caption.is_empty() {
            form = form.note(caption)
        }
    }
    for action in rows(key, "actions").iter().filter(|a| a[2] == true) {
        let key = key.clone();
        let kind = action[0].as_str().unwrap_or_default().to_owned();
        form = form.secondary(action[1].as_str().unwrap_or_default(), move || {
            edit(&kind, personal, &key)
        });
    }
    form
}

pub(super) fn trust(personal: bool, missing_host: Option<&str>) -> Form {
    let (title, action) = if missing_host.is_some() {
        (
            tr("Host-Schlüssel fehlt"),
            tr("Schlüssel vertrauen und erneut verbinden"),
        )
    } else {
        (tr("Host-Schlüssel hinzufügen"), tr("Vertrauen"))
    };
    let form = Form::new(
        title,
        action,
        TRUST,
        json!({"personal":personal,"trust":"trust"}),
    )
    .note(tr(
        "Vergleiche den Schlüssel vorher mit einer vertrauenswürdigen Quelle.",
    ));
    let form = if let Some(host) = missing_host {
        form.note(host).note(&format!("{host} ssh-ed25519 AAAA…"))
    } else {
        form.note("git.example.org ssh-ed25519 AAAA…")
            .note("[git.example.org]:2222 ssh-ed25519 AAAA…")
    };
    let expected = missing_host.map(str::to_owned);
    form.multiline("publicKey", tr("Öffentlicher Host-Schlüssel"), "")
        .prepare(move |v| {
            trim(v, "publicKey")?;
            if let Some(expected) = &expected {
                let mut fields = text(v, "publicKey").split_ascii_whitespace();
                let host = match fields.next() {
                    Some("@cert-authority") => fields.next(),
                    first => first,
                };
                if host != Some(expected.as_str()) {
                    return Err(tr("Der Eintrag muss für den angezeigten Host gelten.").into());
                }
            }
            Ok(())
        })
}

pub(super) fn edit(action: &str, personal: bool, key: &Value) {
    let args = json!({"id":key["id"],"personal":personal});
    let fp = text(key, "fingerprint");
    let remove = tr("Entfernen");
    match action {
        "trust" => trust(personal, None),
        "distrust" => Form::new(
            tr("Vertrauen entziehen?"),
            tr("Entziehen"),
            TRUST,
            json!({"personal":personal,"trust":"distrust","publicKey":key["publicKey"]}),
        )
        .note(fp),
        "rename" => Form::new(
            tr("SSH-Schlüssel umbenennen"),
            tr("Speichern"),
            "renameSSHKey",
            args,
        )
        .field("name", "Name", "text", text(key, "name"))
        .prepare(|v| trim(v, "name")),
        "revoke" => Form::new(
            tr("Repo-Zugriff widerrufen und Schlüssel löschen?"),
            remove,
            "revokeRepositoryKey",
            args,
        )
        .note(fp),
        "delete" => Form::new(tr("Schlüssel löschen?"), remove, "deleteSSHKey", args).note(fp),
        _ => return,
    }
    .save()
}

fn trim(v: &mut Value, k: &str) -> Result<(), String> {
    let value = text(v, k).trim();
    if value.is_empty() {
        return Err(tr("Dieses Feld ist erforderlich.").into());
    }
    v[k] = json!(value);
    Ok(())
}

fn add_key(select: &HtmlSelectElement, k: &Value, selected: bool) {
    let id = k["id"].to_string();
    let mut caption = text(k, "name").to_owned();
    if caption.is_empty() {
        caption = format!("{} {id}", crate::appearance::variant("Schlüssel", "Key"))
    }
    let option = append(select, "option", &caption);
    option.set_attribute("value", &id).unwrap();
    option
        .set_attribute("data-public", text(k, "publicKey"))
        .unwrap();
    if selected {
        select.set_value(&id)
    }
}

fn copy_selected() {
    let row = element("key-copy");
    row.set_text_content(None);
    if let Some(option) = element("auth-key")
        .query_selector("option:checked")
        .unwrap()
        && let Some(key) = option
            .get_attribute("data-public")
            .filter(|s| !s.is_empty())
    {
        forms::copy(&row, tr("Öffentlichen Schlüssel kopieren"), &key)
    }
}

pub(super) fn selector(
    form: &mut Form,
    data: &Value,
    v: &Value,
    purpose: &str,
    generate: Option<bool>,
) {
    let repo = purpose == "repository";
    let select = form.id_selector(
        if repo {
            "input.repositorySshKeyId"
        } else {
            "input.keyId"
        },
        tr("SSH-Schlüssel"),
    );
    select.set_id("auth-key");
    append(&select, "option", tr("Bitte wählen"))
        .set_attribute("value", "")
        .unwrap();
    for key in rows(data, "sshKeys") {
        let current = key["id"] == v[if repo { "repositorySshKeyId" } else { "keyId" }];
        if current
            || key["canDelete"] == true
            || (!repo && key["purpose"] == purpose && key["purposeId"] == v["id"])
        {
            add_key(&select, key, current)
        }
    }
    let Some(personal) = generate else { return };
    append(
        &form.controls,
        "p",
        if repo {
            tr(
                "Hinterlege den öffentlichen Schlüssel beim Git-Server. Bestätige dessen Host-Schlüssel unter Schlüssel → Vertrauenswürdige Hosts.",
            )
        } else {
            tr("Hinterlege den öffentlichen Schlüssel auf der Maschine in ~/.ssh/authorized_keys.")
        },
    );
    let actions = append(&form.controls, "div", "");
    actions.set_class_name("actions");
    append(&actions, "span", "").set_id("key-copy");
    select.set_onchange(Some(
        Closure::<dyn Fn()>::new(copy_selected)
            .into_js_value()
            .unchecked_ref(),
    ));
    copy_selected();
    Form::button(&actions, tr("Neuen SSH-Schlüssel erzeugen"), move || {
        let scope = forms::generation();
        let controls = element("controls");
        controls.set_attribute("inert", "").unwrap();
        let generate = element("generate-key").unchecked_into::<HtmlButtonElement>();
        let apply = element("apply").unchecked_into::<HtmlButtonElement>();
        generate.set_disabled(true);
        apply.set_disabled(true);
        forms::clear_feedback();
        spawn_local(async move {
            let reply = post(GENERATE, json!({"personal":personal,"compatibility":false})).await;
            if scope != forms::generation() {
                return;
            }
            controls.remove_attribute("inert").unwrap();
            generate.set_disabled(false);
            apply.set_disabled(false);
            match reply {
                Ok(data) if data["generateSSHKey"]["id"].is_number() => {
                    add_key(
                        &element("auth-key").unchecked_into(),
                        &data["generateSSHKey"],
                        true,
                    );
                    copy_selected();
                }
                Ok(_) => element("problem").set_text_content(Some(tr("Schlüssel fehlt."))),
                Err(err) => element("problem").set_text_content(Some(&err)),
            }
        });
    })
    .set_id("generate-key");
}
