mod editor;
use super::*;
use actions::inspect;
use editor::machine;
use forms::{load, rows, text};
use settings::pick;

const TARGETS: &str = "machines";

const PROBE: &str = "testMachine";
const PROBE_POOL: &str = "testPool";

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
                    tr("SSH-Hostschlüssel verwalten").into(),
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
                            pool(&data, &owner, &json!({}))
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
                                _ if kind == "pool" => pool(&data, &owner, &v),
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
        "deleteResource",
        json!({"kind":kind,"id":v["id"]}),
    )
    .note(text(v, "name"))
    .save()
}

fn pool(data: &Value, owner: &str, v: &Value) {
    let options: Vec<_> = rows(data, "machines")
        .iter()
        .filter(|m| m["jumpHostOnly"] != true)
        .map(|m| (text(m, "name").to_owned(), m["id"].clone()))
        .collect();
    if options.is_empty() {
        return inspect("Pool", tr("Füge zuerst eine Maschine hinzu."));
    }
    let id = match v["id"].as_str() {
        Some(id) => id.to_owned(),
        None => match receipt_id() {
            Ok(id) => id,
            Err(why) => return inspect("Pool", &why),
        },
    };
    Form::new(
        "Pool",
        tr("Speichern"),
        "savePool",
        json!({"input":{"id":id,"ownerId":owner}}),
    )
    .field("input.name", "Name", "text", text(v, "name"))
    .note(tr("Wähle die Maschinen für diesen Pool aus."))
    .checks("input.memberIds", options, rows(v, "memberIds"))
    .save()
}

fn probe_pool(id: &str, owner: String) {
    load(PROBE_POOL, json!({"id":id}), move |data| {
        let options = rows(&data["testPool"], "machines").iter().map(|m| {
            let status = if m["connected"] == true
                && (m["jumpHostOnly"] == true || m["goose"] == true)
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
    let mut form = Form::new(title, tr("Schließen"), "", json!({}));
    if check["connected"] == true && check["jumpHostOnly"] != true {
        form = form.note(if check["gpuVerified"] == true {
            tr("Goose ist bereit. Die MicroVM hat die GPU erkannt.")
        } else if check["vmVerified"] == true {
            tr("Goose ist in der MicroVM bereit.")
        } else if check["preflight"] == true {
            tr("Voraussetzungen geprüft. Die MicroVM startet beim ersten Einsatz.")
        } else if check["goose"] == true {
            tr("Goose und Git sind einsatzbereit.")
        } else {
            tr("Git ist verfügbar. Für Goose die Worker-Installation und Linux-Isolation prüfen.")
        });
    }
    form.note(text(check, "error"))
        .note(text(sandbox, "mode"))
        .note(text(sandbox, "level"))
        .note(text(sandbox, "error"))
        .save()
}

pub(super) fn confirm_host(k: &Value, retry: impl Fn(Value) + 'static) {
    let (title, mutation, args) = if !text(k, "repositorySourceId").is_empty() {
        (
            tr("Git-Host-Schlüssel prüfen"),
            "trustRepositoryHostKey",
            json!({"sourceId":k["repositorySourceId"],"host":k["host"],"publicKey":k["publicKey"],"previousFingerprint":text(k,"previousFingerprint")}),
        )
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
