pub(super) mod editor;
use super::*;
use forms::{load, rows, text};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::js_sys;

const PROBE: &str = "testMachine";

pub(super) fn remove_pool(v: &Value) {
    Form::new(
        tr("Eintrag löschen?"),
        tr("Endgültig löschen"),
        "deleteResource",
        json!({"kind":"pool","id":v["id"]}),
    )
    .note(text(v, "name"))
    .note(tr("Der Pool wird aus den betroffenen Unterhaltungen entfernt."))
    .note(tr("Laufende betroffene Unterhaltungen werden angehalten. Arbeitsverzeichnisse bleiben erhalten."))
    .save()
}

pub(super) fn probe_pool(id: &str) {
    let list = Form::new(tr("Pool-Verbindungen"), tr("Schließen"), "", json!({})).preview("div");
    let status = forms::append(&list, "p", tr("Maschinen werden geladen …"));
    let _ = status.set_attribute("role", "status");
    let entries = forms::append(&list, "div", "");
    let _ = entries.set_attribute("aria-live", "polite");
    let mut checks = Vec::<web_sys::Element>::new();
    let mut completed = 0;
    let mut received = false;
    let mut failed = false;
    let update = Closure::<dyn FnMut(String)>::new(move |frame: String| {
        let Ok(value) = serde_json::from_str::<Value>(&frame) else {
            if !failed && (!received || completed < checks.len()) {
                status.set_text_content(Some(tr("Verbindungstest unterbrochen.")));
            }
            return;
        };
        if let Some(error) = value["error"].as_str() {
            status.set_text_content(Some(error));
            failed = true;
        } else if let Some(members) = value["members"].as_array() {
            received = true;
            status.set_text_content(Some(if members.is_empty() {
                tr("Dieser Pool enthält keine Maschinen.")
            } else {
                tr("Verbindungen werden geprüft …")
            }));
            for member in members {
                let (name, action) = settings::list_row(&entries);
                let label = member["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| text(member, "host"));
                forms::append(&name, "strong", label);
                checks.push(forms::append(&action, "span", tr("Ausstehend")));
            }
        } else if let Some(index) = value["index"].as_u64()
            && let Some(check) = checks.get(index as usize)
        {
            let report = &value["result"];
            if report.is_null() {
                check.set_text_content(Some(tr("Wird geprüft …")));
                return;
            }
            let label = if report["worker"] == true && report["connected"] == true {
                tr("Bereit")
            } else if report["connected"] == true {
                tr("MicroVM nicht verfügbar")
            } else {
                tr("Keine SSH-Verbindung")
            };
            check.set_text_content(Some(label));
            completed += 1;
            if completed == checks.len() {
                status.set_text_content(Some(tr("Verbindungstest abgeschlossen.")));
            }
        }
    });
    pool_socket(&list, id, update.into_js_value().unchecked_ref());
}

#[wasm_bindgen(inline_js = r#"
export function pool_socket(list, id, update) {
    const socket = new WebSocket("/pool-test/" + encodeURIComponent(id));
    const observer = new MutationObserver(() => {
        if (!list.isConnected) {
            observer.disconnect();
            socket.close();
        }
    });
    observer.observe(list.parentElement, {childList: true});
    socket.onmessage = event => { if (list.isConnected) update(event.data); };
    socket.onclose = () => {
        observer.disconnect();
        if (list.isConnected) update("");
    };
}
"#)]
extern "C" {
    fn pool_socket(list: &web_sys::Element, id: &str, update: &js_sys::Function);
}

pub(super) fn probe(id: &str) {
    load(PROBE, json!({"id":id}), |data| result(&data["testMachine"]))
}

fn result(check: &Value) {
    if let Some(host) = check["missingHostKey"].as_str() {
        Form::new(
            tr("SSH-Hostschlüssel fehlt"),
            tr("Schließen"),
            "",
            json!({}),
        )
        .note(host)
        .note(tr(
            "Trage den geprüften Hostschlüssel unter known_hosts in der Maschinen-YAML ein.",
        ))
        .save();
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
