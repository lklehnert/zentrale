//! Public key descriptions and operations for personal and global keyrings.
use super::*;
use crate::browser::label as tr;
use crate::browser::post;
use forms::{append, element, rows, text};
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlButtonElement, HtmlSelectElement};

const LIST: &str = "query($personal:Boolean!){
  sshKeys(personal:$personal){id name publicKey fingerprint canDelete canRevoke usages{kind name projectId}}
  trustedKeys(personal:$personal){publicKey fingerprint}
  projects(limit:500) @skip(if:$personal){id name}
}";
pub(super) const TRUST: &str = "mutation($publicKey:String!,$trust:String!,$personal:Boolean!){
  trustHostKey(publicKey:$publicKey,trust:$trust,personal:$personal)}";
pub(super) const GENERATE: &str = "mutation($personal:Boolean!,$compatibility:Boolean!){generateSSHKey(personal:$personal,compatibility:$compatibility){id publicKey}}";

fn describe(data: &Value, hosts: bool) -> Vec<Value> {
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
    let algorithm = match text(key, "publicKey").split_whitespace().next() {
        Some("ssh-mldsa44-ed25519") => "ML-DSA-44 + Ed25519",
        Some("ssh-ed25519") => "Ed25519",
        Some(a) if a.starts_with("ecdsa-") => "ECDSA",
        Some(a) => a,
        None => "SSH",
    };
    let name = if hosts {
        tr("Vertrauenswürdiger Host", "Trusted host").to_string()
    } else {
        [key]
            .into_iter()
            .chain(repo)
            .chain(pool)
            .map(|k| text(k, "name"))
            .find(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{} {}", tr("Schlüssel", "Key"), key["id"]))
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
            tr("Projekte:", "Projects:")
        } else {
            tr("Verwendet von", "Used by")
        };
        format!("{label} {}", names.join(", "))
    } else if repo.is_some() {
        tr(
            "Das Repository ist weiterhin verbunden.",
            "The repository is still connected.",
        )
        .into()
    } else {
        tr("Nicht verwendet", "Not in use").into()
    };
    let mut badges = vec![algorithm];
    if repo.is_some() {
        badges.push("Deploy-Key")
    }
    if pool.is_some() {
        badges.push(tr("Pool-Schlüssel", "Pool key"))
    }
    let mut actions = vec![];
    if hosts {
        actions.push(("distrust", tr("Vertrauen entziehen", "Revoke trust"), true));
    } else {
        actions.push(("rename", tr("Umbenennen", "Rename"), true));
        if key["canRevoke"] == true {
            actions.push((
                "revoke",
                tr(
                    "Repo-Zugriff widerrufen und Schlüssel löschen",
                    "Revoke repository access and delete key",
                ),
                true,
            ));
        }
        actions.push((
            "delete",
            tr("Entfernen", "Remove"),
            key["canDelete"] == true,
        ));
    }
    json!({"id":key["id"],"fingerprint":key["fingerprint"],"publicKey":key["publicKey"],"name":name,
               "badges":badges,"usage":usage,"actions":actions})
}

#[wasm_bindgen]
pub fn key_rows(data: &str) -> Result<String, JsValue> {
    let data = serde_json::from_str(data).map_err(|_| "Invalid key data")?;
    Ok(json!([describe(&data, false), describe(&data, true)]).to_string())
}

#[wasm_bindgen]
pub fn key_query(create: bool) -> String {
    if create { GENERATE } else { LIST }.into()
}

pub(super) fn open(personal: bool, hosts: bool) {
    forms::load(LIST, json!({"personal":personal}), move |data| {
        let title = if personal {
            tr("Persönliche SSH-Schlüssel", "Personal SSH keys")
        } else {
            tr("Globale SSH-Schlüssel", "Global SSH keys")
        };
        let items = describe(&data, hosts);
        let mut form = Form::new(title, tr("Weiter", "Next"), "", json!({}));
        let mut options = if hosts {
            form = form.secondary(tr("Eigene Schlüssel", "My keys"), move || {
                open(personal, false)
            });
            vec![(
                tr("Host-Schlüssel hinzufügen", "Add host key").to_string(),
                json!("trust"),
            )]
        } else {
            form = form.secondary(tr("Vertrauenswürdige Hosts", "Trusted hosts"), move || {
                open(personal, true)
            });
            vec![
                (
                    tr("SSH-Schlüssel erzeugen", "Generate SSH key").to_string(),
                    json!("generate"),
                ),
                (
                    tr("ECDSA für ältere Server", "ECDSA for older servers").to_string(),
                    json!("compatibility"),
                ),
            ]
        };
        options.extend(items.into_iter().map(|k| {
            (
                format!("{} · {}", text(&k, "name"), text(&k, "fingerprint")),
                k,
            )
        }));
        form.choose(tr("Schlüssel", "Key"), options, move |key| {
            if let Some(action) = key.as_str() {
                if action == "trust" {
                    return edit(action, personal, &key);
                }
                return Form::new(
                    title,
                    tr("Erzeugen", "Generate"),
                    GENERATE,
                    json!({"personal":personal,"compatibility":action=="compatibility"}),
                )
                .note(if action == "compatibility" {
                    "ECDSA P-521"
                } else {
                    "ML-DSA-44 + Ed25519"
                })
                .show(move |data| public(&data["generateSSHKey"], personal).save());
            }
            public(&key, personal).save();
        });
    })
}

fn public(key: &Value, personal: bool) -> Form {
    let title = tr("Öffentlicher Schlüssel", "Public key");
    let value = text(key, "publicKey");
    let mut form = Form::new(title, tr("Schließen", "Close"), "", json!({})).readonly(title, value);
    forms::copy(
        &form.controls,
        tr("Öffentlichen Schlüssel kopieren", "Copy public key"),
        value,
    );
    for caption in [text(key, "fingerprint"), text(key, "usage")] {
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

pub(super) fn edit(action: &str, personal: bool, key: &Value) {
    let args = json!({"id":key["id"]});
    let fp = text(key, "fingerprint");
    let remove = tr("Entfernen", "Remove");
    match action {
        "trust" => Form::new(
            tr("Host-Schlüssel hinzufügen", "Add host key"),
            tr("Vertrauen", "Trust"),
            TRUST,
            json!({"personal":personal,"trust":"trust"}),
        )
        .note(tr(
            "Vergleiche den Schlüssel vorher mit einer vertrauenswürdigen Quelle.",
            "Check the key against a trusted source first.",
        ))
        .multiline(
            "publicKey",
            tr("Öffentlicher Host-Schlüssel", "Public host key"),
            "",
        )
        .prepare(|v| trim(v, "publicKey")),
        "distrust" => Form::new(
            tr("Vertrauen entziehen?", "Revoke trust?"),
            tr("Entziehen", "Revoke"),
            TRUST,
            json!({"personal":personal,"trust":"distrust","publicKey":key["publicKey"]}),
        )
        .note(fp),
        "rename" => Form::new(
            tr("SSH-Schlüssel umbenennen", "Rename SSH key"),
            tr("Speichern", "Save"),
            "mutation($id:Int!,$name:String!){renameSSHKey(id:$id,name:$name)}",
            args,
        )
        .field("name", "Name", "text", text(key, "name"))
        .prepare(|v| trim(v, "name")),
        "revoke" => Form::new(
            tr(
                "Repo-Zugriff widerrufen und Schlüssel löschen?",
                "Revoke repository access and delete key?",
            ),
            remove,
            "mutation($id:Int!){revokeRepositoryKey(id:$id)}",
            args,
        )
        .note(fp),
        "delete" => Form::new(
            tr("Schlüssel löschen?", "Delete key?"),
            remove,
            "mutation($id:Int!){deleteSSHKey(id:$id)}",
            args,
        )
        .note(fp),
        _ => return,
    }
    .save()
}

fn trim(v: &mut Value, k: &str) -> Result<(), String> {
    let value = text(v, k).trim();
    if value.is_empty() {
        return Err(tr("Dieses Feld ist erforderlich.", "This field is required.").into());
    }
    v[k] = json!(value);
    Ok(())
}

fn add_key(select: &HtmlSelectElement, k: &Value, selected: bool) {
    let id = k["id"].to_string();
    let mut caption = text(k, "name").to_owned();
    if caption.is_empty() {
        caption = format!("{} {id}", tr("Schlüssel", "Key"))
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
        forms::copy(
            &row,
            tr("Öffentlichen Schlüssel kopieren", "Copy public key"),
            &key,
        )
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
        tr("SSH-Schlüssel", "SSH key"),
    );
    select.set_id("auth-key");
    append(&select, "option", tr("Bitte wählen", "Choose a key"))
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
                "Add the public key to the Git server. Verify its host key under Keys → Trusted hosts.",
            )
        } else {
            tr(
                "Hinterlege den öffentlichen Schlüssel auf der Maschine in ~/.ssh/authorized_keys.",
                "Add the public key to ~/.ssh/authorized_keys on the machine.",
            )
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
    Form::button(
        &actions,
        tr("Neuen SSH-Schlüssel erzeugen", "Generate a new SSH key"),
        move || {
            let scope = forms::generation();
            let controls = element("controls");
            controls.set_attribute("inert", "").unwrap();
            let generate = element("generate-key").unchecked_into::<HtmlButtonElement>();
            let apply = element("apply").unchecked_into::<HtmlButtonElement>();
            generate.set_disabled(true);
            apply.set_disabled(true);
            forms::clear_feedback();
            spawn_local(async move {
                let reply =
                    post(GENERATE, json!({"personal":personal,"compatibility":false})).await;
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
                    Ok(_) => element("problem")
                        .set_text_content(Some(tr("Schlüssel fehlt.", "Missing key."))),
                    Err(err) => element("problem").set_text_content(Some(&err)),
                }
            });
        },
    )
    .set_id("generate-key");
}
