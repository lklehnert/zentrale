use super::*;
use actions::inspect;
use forms::{load, rows, text};
use settings::pick;
use zentrale_engine::config;

const TARGETS: &str = "query($personal:Boolean!){
    machines(limit:500,personal:$personal) {
      id name host port user keyId jumps jumpHostOnly properties sandbox singleUser containers
      microVMCommand workspaceRoot gpuDevices storage{id path shared description} quotaCommand
    }
    pools(limit:500,personal:$personal){id name keyId}
    sshKeys(personal:$personal){id name purpose purposeId fingerprint publicKey}
    trustedKeys(personal:$personal){publicKey fingerprint}
}";

const TRUST: &str = "mutation($publicKey:String!,$trust:String!,$personal:Boolean!){
    trustHostKey(publicKey:$publicKey,trust:$trust,personal:$personal)}";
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
                ("Maschine hinzufügen".into(), json!({"kind":"machine"})),
                ("Pool hinzufügen".into(), json!({"kind":"pool"})),
                (
                    "SSH-Hostschlüssel verwalten".into(),
                    json!({"kind":"trust"}),
                ),
            ];
            for (list, kind, label) in [
                ("machines", "machine", "Maschine"),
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
                "Meine Maschinen und Pools"
            } else {
                "Globale Maschinen und Pools"
            };
            Form::new(title, "Weiter", "", json!({})).choose("Ziel", options, move |mut entry| {
                let v = entry["item"].take();
                let kind = text(&entry, "kind").to_owned();
                if kind == "trust" {
                    return trusted(&data, personal);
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
                let mut form =
                    Form::new(text(&v, "name"), "Weiter", "", json!({})).note(text(&v, "id"));
                if let Some(key) = key {
                    form = form.note(text(key, "publicKey"))
                }
                let (owner, data) = (owner.clone(), data.clone());
                form.choose(
                    "Aktion",
                    pick(&[
                        ("Bearbeiten", "edit"),
                        ("Verbindung testen", "test"),
                        ("Löschen", "delete"),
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
            });
        })
    }
}

pub(super) fn remove(kind: &str, v: &Value) {
    Form::new(
        "Eintrag löschen?",
        "Endgültig löschen",
        "mutation($kind:String!,$id:String!){deleteResource(kind:$kind,id:$id)}",
        json!({"kind":kind,"id":v["id"]}),
    )
    .note(text(v, "name"))
    .save()
}

fn machine(data: &Value, owner: &str, mut v: Value) {
    if v["id"].is_null() {
        let id = match receipt_id() {
            Ok(id) => id,
            Err(why) => return inspect("Maschine", &why),
        };
        v = json!({"id":id,"port":22,"sandbox":"auto","workspaceRoot":"~/.local/share/zentrale/projects"});
    }
    v["ownerId"] = json!(owner);
    let keys: Vec<_> = rows(data, "sshKeys")
        .iter()
        .filter(|k| text(k, "purpose").is_empty() || k["id"] == v["keyId"])
        .map(|k| {
            (
                format!("{} · {}", text(k, "name"), text(k, "fingerprint")),
                k["id"].clone(),
            )
        })
        .collect();
    if keys.is_empty() {
        return inspect(
            "SSH-Schlüssel",
            "Erzeuge zuerst einen freien Schlüssel in der SSH-Schlüsselverwaltung.",
        );
    }
    let mut form = Form::new(
        "Maschine",
        "Speichern",
        "mutation($input:MachineInput!){saveMachine(input:$input){id}}",
        json!({"input":v}),
    )
    .field("input.name", "Name", "text", text(&v, "name"))
    .field("input.host", "Host", "text", text(&v, "host"))
    .field("input.port", "SSH-Port", "number", &v["port"].to_string())
    .field("input.user", "SSH-Benutzer", "text", text(&v, "user"))
    .select("input.keyId", "SSH-Schlüssel", keys, &v["keyId"])
    .check(
        "input.jumpHostOnly",
        "Nur als Jump-Host",
        v["jumpHostOnly"] == true,
    );
    for other in rows(data, "machines").iter().filter(|o| o["id"] != v["id"]) {
        form = form.note(&format!("{} · {}", text(other, "name"), text(other, "id")));
    }
    form.list(
        "input.jumps",
        "Jump-Hosts in Reihenfolge (IDs, kommagetrennt)",
        &v["jumps"],
    )
    .field(
        "input.workspaceRoot",
        "Arbeitsverzeichnis",
        "blank",
        text(&v, "workspaceRoot"),
    )
    .select(
        "input.sandbox",
        "Sandbox",
        pick(&[
            ("Automatisch", "auto"),
            ("MicroVM", "microvm"),
            ("Bubblewrap", "bwrap"),
            ("Keine Isolation", "none"),
        ]),
        &v["sandbox"],
    )
    .check(
        "input.singleUser",
        "Einzelbenutzersystem",
        v["singleUser"] == true,
    )
    .check("input.containers", "Container", v["containers"] == true)
    .list(
        "input.properties",
        "Eigenschaften (kommagetrennt)",
        &v["properties"],
    )
    .list(
        "input.gpuDevices",
        "GPU-PCI-Adressen (kommagetrennt)",
        &v["gpuDevices"],
    )
    .field(
        "input.microVMCommand",
        "Eigener VM-Runner (optional)",
        "blank",
        text(&v, "microVMCommand"),
    )
    .prepare(|args| {
        let m = &mut args["input"];
        if let Some(devices) = m["gpuDevices"].as_array_mut() {
            for device in devices {
                if let Some(d) = device.as_str() {
                    *device = json!(d.to_lowercase());
                }
            }
        }
        config::machine(m, true)
    })
    .save()
}

fn pool(id: &str, personal: bool) {
    let args = json!({"personal":personal,"poolId":if id.is_empty(){Value::Null}else{json!(id)}});
    let edit = move |yaml: &str| {
        Form::new("Pool","Speichern",
            "mutation($yaml:String!,$poolId:String,$personal:Boolean!){savePool(yaml:$yaml,poolId:$poolId,personal:$personal){id}}",args.clone())
            .note("Zentrale verwaltet den SSH-Schlüssel für den Pool.")
            .multiline("yaml","Pool-Konfiguration (YAML)",yaml).save()
    };
    if id.is_empty() {
        edit(
            "id: pool\nname: Pool\nshared_home: true\nmax_machines: 1\nmachines:\n  - id: worker\n    name: Worker\n    host: \n    user: \n",
        );
    } else {
        load(
            "query($id:String!){poolConfiguration(poolId:$id)}",
            json!({"id":id}),
            move |data| edit(text(&data, "poolConfiguration")),
        )
    }
}

fn trusted(data: &Value, personal: bool) {
    let mut options = vec![("Hostschlüssel hinzufügen".to_owned(), Value::Null)];
    options.extend(
        rows(data, "trustedKeys")
            .iter()
            .map(|k| (text(k, "fingerprint").to_owned(), k.clone())),
    );
    Form::new("SSH-Hostschlüssel", "Weiter", "", json!({})).choose(
        "Vertraute Schlüssel",
        options,
        move |k| {
            if k.is_null() {
                Form::new(
                    "SSH-Hostschlüssel",
                    "Vertrauen",
                    TRUST,
                    json!({"personal":personal,"trust":"trust"}),
                )
                .note("Vergleiche den Schlüssel vorher mit einer vertrauenswürdigen Quelle.")
                .field("publicKey", "Öffentlicher Schlüssel", "text", "")
                .save()
            } else {
                Form::new(
                    "Vertrauen entziehen?",
                    "Entziehen",
                    TRUST,
                    json!({"personal":personal,"trust":"distrust","publicKey":k["publicKey"]}),
                )
                .note(text(&k, "fingerprint"))
                .note(text(&k, "publicKey"))
                .save()
            }
        },
    )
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
                "Fehler"
            };
            (format!("{} · {status}", text(m, "name")), m.clone())
        });
        Form::new("Pool-Verbindungen", "Details", "", json!({})).choose(
            "Maschine",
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
        "SSH verbunden"
    } else {
        "Keine SSH-Verbindung"
    };
    Form::new(title, "Schließen", "", json!({}))
        .note(text(check, "error"))
        .note(text(sandbox, "mode"))
        .note(text(sandbox, "level"))
        .note(text(sandbox, "error"))
        .save()
}

pub(super) fn confirm_host(k: &Value, retry: impl Fn(Value) + 'static) {
    use crate::browser::label;
    let (title, mutation, args) = if !text(k, "repositorySourceId").is_empty() {
        (label("Git-Host-Schlüssel prüfen","Review Git host key"),
        "mutation($sourceId:String!,$host:String!,$publicKey:String!,$previousFingerprint:String!){
        trustRepositoryHostKey(sourceId:$sourceId,host:$host,publicKey:$publicKey,previousFingerprint:$previousFingerprint)}",
        json!({"sourceId":k["repositorySourceId"],"host":k["host"],"publicKey":k["publicKey"],"previousFingerprint":text(k,"previousFingerprint")}))
    } else {
        (
            label("Host-Schlüssel prüfen", "Review host key"),
            TRUST,
            json!({"publicKey":k["publicKey"],"trust":"trust","personal":!text(k,"ownerId").is_empty()}),
        )
    };
    let mut form = Form::new(
        title,
        label(
            "Schlüssel vertrauen und erneut verbinden",
            "Trust key and reconnect",
        ),
        mutation,
        args,
    )
    .note(text(k, "host"));
    let previous = text(k, "previousFingerprint");
    if !previous.is_empty() {
        form = form
            .note(label("Bisheriger Fingerabdruck", "Previous fingerprint"))
            .note(previous);
    }
    form.note(label(
        "Vergleiche den neuen Fingerabdruck mit einer vertrauenswürdigen Quelle.",
        "Check the new fingerprint against a trusted source.",
    ))
    .note(text(k, "fingerprint"))
    .note(text(k, "publicKey"))
    .show(retry);
}
