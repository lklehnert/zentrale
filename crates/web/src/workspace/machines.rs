pub(super) mod editor;
use super::*;
use actions::inspect;
use forms::{load, rows, text};

const PROBE: &str = "testMachine";
const PROBE_POOL: &str = "testPool";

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

pub(super) fn pool(data: &Value, owner: &str, v: &Value) {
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

pub(super) fn probe_pool(id: &str, owner: String) {
    load(PROBE_POOL, json!({"id":id}), move |data| {
        let options = rows(&data["testPool"], "machines").iter().map(|m| {
            let status = if m["connected"] == true
                && (m["jumpHostOnly"] == true || m["worker"] == true)
                && text(m, "error").is_empty()
                && text(&m["sandbox"], "error").is_empty()
            {
                "OK"
            } else {
                tr("Fehler")
            };
            (format!("{}, {status}", text(m, "name")), m.clone())
        });
        Form::new(tr("Pool-Verbindungen"), "Details", "", json!({})).choose(
            tr("Maschine"),
            options,
            move |m| result(text(&m, "machineId").to_owned(), owner.clone(), &m),
        )
    })
}

pub(super) fn probe(id: &str, owner: String) {
    let id = id.to_owned();
    load(PROBE, json!({"id":id}), move |data| {
        result(id, owner, &data["testMachine"])
    })
}

fn result(id: String, owner: String, check: &Value) {
    if let Some(host) = check["missingHostKey"].as_str() {
        keys::trust(!owner.is_empty(), Some(host)).show(move |_| probe(&id, owner.clone()));
        return;
    }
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
            tr("Die MicroVM und ihre GPU sind einsatzbereit.")
        } else if check["vmVerified"] == true {
            tr("Die MicroVM ist einsatzbereit.")
        } else if check["preflight"] == true {
            tr("Voraussetzungen geprüft. Die MicroVM startet beim ersten Einsatz.")
        } else {
            tr("Die MicroVM konnte nicht geprüft werden. Prüfe die Worker-Installation und die VM-Voraussetzungen.")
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
