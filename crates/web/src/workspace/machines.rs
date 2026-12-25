mod editor;
use super::*;
use actions::inspect;
use editor::machine;
use forms::{load, rows, text};
use settings::pick;

const TARGETS: &str = "query($personal:Boolean!){
    machines(limit:500,personal:$personal) {
      id name host port user keyId jumps jumpHostOnly properties sandbox singleUser containers
      microVMCommand workspaceRoot gpuDevices storage{id path shared description} quotaCommand
    }
    pools(limit:500,personal:$personal){id name keyId}
    sshKeys(personal:$personal){id name purpose purposeId canDelete fingerprint publicKey}
}";

const PROBE: &str = "mutation($id:String!){testMachine(id:$id){connected error
    hostKey{host fingerprint publicKey ownerId} sandbox{mode level error}}}";
const PROBE_POOL: &str = "mutation($id:String!){testPool(id:$id){machines{machineId name host port
    connected error hostKey{host fingerprint publicKey ownerId} sandbox{mode level error}}}}";

impl Workspace {
    pub(super) fn machines(&self, personal: bool) {
        let owner = if personal {
            text(&self.account, "id")
        } else {
            ""
        }
        .to_owned();
        load(TARGETS, json!({"personal":personal}), move |data| {
            let mut options = vec![
                (tr("Maschine hinzufügen").into(), json!({"kind":"machine"})),
                (tr("Pool hinzufügen").into(), json!({"kind":"pool"})),
                (
                    "SSH-Hostschlüssel verwalten".into(),
                    json!({"kind":"trust"}),
                ),
            ];
            for (list, kind, label) in [
                ("machines", "machine", tr("Maschine")),
                ("pools", "pool", "Pool"),
            ] {
                options.extend(rows(&data, list).iter().map(|v| {
                    (
                        format!("{label} · {}", text(v, "name")),
                        json!({"kind":kind,"item":v}),
                    )
                }));
            }
            let title = if personal {
                tr("Meine Maschinen und Pools")
            } else {
                tr("Globale Maschinen und Pools")
            };
            Form::new(title, tr("Weiter"), "", json!({})).choose(
                "Ziel",
                options,
                move |mut entry| {
                    let v = entry["item"].take();
                    let kind = text(&entry, "kind").to_owned();
                    if kind == "trust" {
                        return keys::open(personal, true);
                    }
                    if v.is_null() {
                        return if kind == "pool" {
                            pool("", personal)
                        } else {
                            machine(&data, &owner, json!({}))
                        };
                    }
                    let key = rows(&data, "sshKeys")
                        .iter()
                        .find(|k| k["id"] == v["keyId"]);
                    let mut form = Form::new(text(&v, "name"), tr("Weiter"), "", json!({}))
                        .note(text(&v, "id"));
                    if let Some(key) = key {
                        form = form.note(text(key, "publicKey"))
                    }
                    let (owner, data) = (owner.clone(), data.clone());
                    form.choose(
                        tr("Aktion"),
                        pick(&[
                            (tr("Bearbeiten"), "edit"),
                            (tr("Verbindung testen"), "test"),
                            (tr("Löschen"), "delete"),
                        ]),
                        move |op| {
                            let id = text(&v, "id");
                            match op.as_str() {
                                Some("delete") => remove(&kind, &v),
                                Some("test") if kind == "pool" => probe_pool(id, owner.clone()),
                                Some("test") => probe(id, owner.clone()),
                                _ if kind == "pool" => pool(id, personal),
                                _ => machine(&data, &owner, v.clone()),
                            }
                        },
                    )
                },
            );
        })
    }
}

pub(super) fn remove(kind: &str, v: &Value) {
    Form::new(
        tr("Eintrag löschen?"),
        tr("Endgültig löschen"),
        "mutation($kind:String!,$id:String!){deleteResource(kind:$kind,id:$id)}",
        json!({"kind":kind,"id":v["id"]}),
    )
    .note(text(v, "name"))
    .save()
}

pub(super) fn configure(owner: &str, id: &str) {
    let owner = owner.to_owned();
    let id = id.to_owned();
    load(
        TARGETS,
        json!({"personal":!owner.is_empty()}),
        move |data| {
            let initial = if id.is_empty() {
                json!({})
            } else if let Some(record) =
                rows(&data, "machines").iter().find(|item| item["id"] == id)
            {
                record.clone()
            } else {
                return inspect("SSH", tr("Maschine nicht gefunden."));
            };
            machine(&data, &owner, initial)
        },
    );
}

pub(super) fn pool(id: &str, personal: bool) {
    use crate::browser::post;
    use forms::{Submitted, append, element};
    use web_sys::{Element, HtmlElement};

    const SAVE: &str = "mutation($yaml:String!,$poolId:String,$personal:Boolean!){savePool(yaml:$yaml,poolId:$poolId,personal:$personal){id}}";
    let mut args = json!({"personal":personal});
    let title = if id.is_empty() {
        tr("Pool-Konfiguration")
    } else {
        args["poolId"] = json!(id);
        tr("Pool bearbeiten")
    };
    let edit = move |yaml: &str| {
        let form = Form::new(title,tr("Speichern"),SAVE,args)
            .note(tr("Zentrale verwaltet den SSH-Schlüssel. Hostschlüssel und CAs gehören unter known_hosts."))
            .note(tr("workspace_root muss auf allen Maschinen dieselbe dauerhafte Freigabe bezeichnen. Bei gemeinsamem Home ist ein Pfad unter ~/ möglich."))
            .multiline("yaml","YAML",yaml);
        let source: Element = form.control("yaml");
        let input = || {
            element("controls")
                .query_selector(".code-editor textarea")
                .unwrap()
                .unwrap_or_else(|| {
                    element("controls")
                        .query_selector("[name=yaml]")
                        .unwrap()
                        .unwrap()
                })
                .unchecked_into::<HtmlElement>()
        };
        form.controls
            .unchecked_ref::<HtmlElement>()
            .set_oninput(Some(
                Closure::<dyn Fn()>::new(move || {
                    element("problem").set_text_content(None);
                    let field = input();
                    let _ = field.set_attribute("aria-invalid", "false");
                    let _ = field.remove_attribute("aria-describedby");
                })
                .into_js_value()
                .unchecked_ref(),
            ));
        form.execute(
            move |args, _| async move {
                let result = if text(&args, "yaml").trim().is_empty() {
                    Err(tr("Bitte YAML eingeben.").into())
                } else {
                    post(SAVE, args).await
                };
                Ok(match result {
                    Ok(data) => Submitted::Finish(data),
                    Err(message) => Submitted::Update(Box::new(move || {
                        append(&element("problem"), "span", &message).set_id("yaml-error");
                        let field = input();
                        let _ = field.set_attribute("aria-invalid", "true");
                        let _ = field.set_attribute("aria-describedby", "yaml-error");
                        let _ = field.focus();
                    })),
                })
            },
            |_| {},
        );
        files::code_editor(source, "YAML", true);
    };
    if id.is_empty() {
        let key = if personal {
            match receipt_id() {
                Ok(id) => id,
                Err(why) => return inspect("Pool", &why),
            }
        } else {
            "rechenpool".to_owned()
        };
        edit(&format!(
            "id: {key}
name: Rechenpool
max_machines: 1
shared_home: false
workspace_root: /srv/zentrale/projects
single_user: true
sandbox: auto
machines:
  - id: worker-1
    name: Worker 1
    host: worker.example.org
    user: user
    properties: [GPU]
"
        ));
    } else {
        load(
            "query($poolId:String!){poolConfiguration(poolId:$poolId)}",
            json!({"poolId":id}),
            move |data| edit(text(&data, "poolConfiguration")),
        )
    }
}

fn probe_pool(id: &str, owner: String) {
    load(PROBE_POOL, json!({"id":id}), move |data| {
        let options = rows(&data["testPool"], "machines").iter().map(|m| {
            let status = if m["connected"] == true
                && text(m, "error").is_empty()
                && text(&m["sandbox"], "error").is_empty()
            {
                "OK"
            } else {
                tr("Fehler")
            };
            (format!("{} · {status}", text(m, "name")), m.clone())
        });
        Form::new(tr("Pool-Verbindungen"), "Details", "", json!({})).choose(
            tr("Maschine"),
            options,
            move |m| result(text(&m, "machineId").to_owned(), owner.clone(), &m),
        )
    })
}

fn probe(id: &str, owner: String) {
    let id = id.to_owned();
    load(PROBE, json!({"id":id}), move |data| {
        result(id, owner, &data["testMachine"])
    })
}

fn result(id: String, owner: String, check: &Value) {
    let k = &check["hostKey"];
    if !text(k, "publicKey").is_empty() && text(k, "ownerId") == owner {
        confirm_host(k, move |_| probe(&id, owner.clone()));
        return;
    }
    let sandbox = &check["sandbox"];
    let title = if check["connected"] == true {
        tr("SSH verbunden")
    } else {
        tr("Keine SSH-Verbindung")
    };
    Form::new(title, tr("Schließen"), "", json!({}))
        .note(text(check, "error"))
        .note(text(sandbox, "mode"))
        .note(text(sandbox, "level"))
        .note(text(sandbox, "error"))
        .save()
}

pub(super) fn confirm_host(k: &Value, retry: impl Fn(Value) + 'static) {
    let (title, mutation, args) = if !text(k, "repositorySourceId").is_empty() {
        (tr("Git-Host-Schlüssel prüfen"),
        "mutation($sourceId:String!,$host:String!,$publicKey:String!,$previousFingerprint:String!){
        trustRepositoryHostKey(sourceId:$sourceId,host:$host,publicKey:$publicKey,previousFingerprint:$previousFingerprint)}",
        json!({"sourceId":k["repositorySourceId"],"host":k["host"],"publicKey":k["publicKey"],"previousFingerprint":text(k,"previousFingerprint")}))
    } else {
        (
            tr("Host-Schlüssel prüfen"),
            keys::TRUST,
            json!({"publicKey":k["publicKey"],"trust":"trust","personal":!text(k,"ownerId").is_empty()}),
        )
    };
    let mut form = Form::new(
        title,
        tr("Schlüssel vertrauen und erneut verbinden"),
        mutation,
        args,
    )
    .note(text(k, "host"));
    let previous = text(k, "previousFingerprint");
    if !previous.is_empty() {
        form = form.note(tr("Bisheriger Fingerabdruck")).note(previous);
    }
    form.note(tr(
        "Vergleiche den neuen Fingerabdruck mit einer vertrauenswürdigen Quelle.",
    ))
    .note(text(k, "fingerprint"))
    .note(text(k, "publicKey"))
    .show(retry);
}
