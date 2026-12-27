use serde_json::Value;

fn phase(key: &str) -> Option<&'static str> {
    Some(match key {
        "starting" => "Terminal-Verbindung wird vorbereitet …",
        "selecting_environment" => "Arbeitsumgebung wird ausgewählt …",
        "connecting" => "SSH-Verbindung wird hergestellt …",
        "checking_environment" => "Arbeitsumgebung wird geprüft …",
        "preparing_environment" => "Arbeitsumgebung wird vorbereitet …",
        "vm_starting" => "VM wird gestartet …",
        "vm_retrying_boot" => "VM startet erneut mit weniger CPUs …",
        "vm_allocating_memory" => "RAM wird zugeteilt …",
        "vm_preparing_guest" => "Fedora wird eingebunden …",
        "vm_installing_packages" => "Fedora-Pakete werden installiert …",
        "vm_preparing_tools" => "VM-Werkzeuge werden eingerichtet …",
        "preparing_sources" => "Dateien und Zugänge werden vorbereitet …",
        "waiting_runtime" => "Warte auf die Arbeitsumgebung …",
        "preparing_terminal" => "Terminal-Aufruf wird vorbereitet …",
        "starting_terminal" => "Terminal-Verbindung wird aufgebaut …",
        _ => return None,
    })
}

pub(super) fn label(kind: &str, detail: &str) -> Option<&'static str> {
    match kind {
        "ready" => Some("Verbunden"),
        "phase" => phase(detail),
        _ => None,
    }
}

pub(super) fn diagnosis(code: u16, body: &Value) -> &str {
    match code {
        0 => "Terminal-Endpunkt nicht erreichbar. Prüfe Netzwerk und Reverse-Proxy.",
        400 => body["message"]
            .as_str()
            .unwrap_or("Terminal-Anfrage abgelehnt."),
        401 => "Terminal-Anmeldung abgelaufen. Bitte neu anmelden.",
        403 => "Terminal-Origin abgelehnt. Prüfe ZENTRALE_ORIGIN und den Reverse-Proxy.",
        200..=299 if body["status"] == "ok" => {
            "Terminal-Endpunkt erreichbar, aber WebSocket-Verbindung fehlgeschlagen. Prüfe WebSocket-Upgrades für /terminal/ im Reverse-Proxy."
        }
        200..=299 | 404 | 405 => {
            "Terminal-Endpunkt nicht gefunden. Prüfe die Weiterleitung von /terminal/ im Reverse-Proxy und die Backend-Version."
        }
        _ => "Terminal-Server nicht verfügbar. Bitte Server-Logs und Reverse-Proxy prüfen.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn distinguishes_vm_boot_from_shell_setup() {
        assert!(!label("phase", "starting").unwrap().contains("VM"));
        assert!(
            !label("phase", "checking_environment")
                .unwrap()
                .contains("gestartet")
        );
        assert!(!label("phase", "preparing_terminal").unwrap().contains("VM"));
        assert_eq!(label("phase", "vm_starting"), Some("VM wird gestartet …"));
        assert_eq!(label("phase", "__proto__"), None);
    }

    #[test]
    fn distinguishes_upgrade_failure_from_http_errors() {
        for (code, body, expected) in [
            (0, Value::Null, "Netzwerk"),
            (
                400,
                json!({"message":"Maschine auswählen"}),
                "Maschine auswählen",
            ),
            (401, Value::Null, "Anmeldung abgelaufen"),
            (403, Value::Null, "ZENTRALE_ORIGIN"),
            (404, Value::Null, "Endpunkt nicht gefunden"),
            (405, Value::Null, "Endpunkt nicht gefunden"),
            (502, Value::Null, "Server nicht verfügbar"),
            (200, Value::Null, "Endpunkt nicht gefunden"),
            (200, json!({"status":"ok"}), "WebSocket-Upgrades"),
        ] {
            assert!(diagnosis(code, &body).contains(expected));
        }
    }
}
