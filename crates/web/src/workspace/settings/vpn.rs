use super::*;
use crate::browser::post;
use forms::{Submitted, append};
use std::cell::RefCell;
use wasm_bindgen_futures::JsFuture;
use web_sys::{ClipboardEvent, File, HtmlInputElement, HtmlTextAreaElement};

const CHANGE: &str = "mutation($action:String!,$profile:String){configureVpn(action:$action,profile:$profile){state endpoint}}";
const LIMIT: usize = 16 * 1024;

fn probe() -> &'static str {
    tr("Verbindung testen")
}
fn enable() -> &'static str {
    tr("VPN aktivieren")
}

pub(in crate::workspace) fn vpn() {
    load(
        "{vpnSettings{available configured enabled endpoint addresses dns lastHandshake state}}",
        json!({}),
        |data| {
            let s = &data["vpnSettings"];
            let active = s["enabled"] == true;
            let stored = s["configured"] == true;
            let state = text(s, "state");
            let status = match state {
                "active" => tr("Tunnel aktiv"),
                "off" => tr("VPN aus · direkte Verbindung"),
                "legacy" => tr("Externes Profil aktiv. Zur Verwaltung den Profil-Mount entfernen."),
                "blocked" => tr("Verkehr gesperrt. VPN erneut aktivieren oder deaktivieren."),
                _ => tr("Die VPN-Steuerung ist nicht verfügbar."),
            };
            let mut form=Form::new("WireGuard",tr("Status aktualisieren"),"",json!({}))
            .note(tr("Gilt für die gesamte Zentrale und lokale VMs. Fernmaschinen nutzen ihr eigenes Netzwerk. Explizite Ausnahmen für SSO und Freigaben bleiben direkt erreichbar."));
            append(&form.controls, "strong", status);
            for (key, name) in [
                ("endpoint", tr("Endpunkt")),
                ("addresses", tr("Tunneladressen")),
                ("dns", "DNS"),
                ("lastHandshake", tr("Letzter Handshake")),
            ] {
                let value = text(s, key);
                if key == "lastHandshake" && active && value.is_empty() {
                    form = form.note(tr("Noch kein Handshake"))
                } else if !value.is_empty() {
                    form = form.note(&format!("{name} · {value}"))
                }
            }
            if s["available"] == true {
                form = form.secondary(
                    if stored {
                        tr("Profil wechseln")
                    } else {
                        tr("Profil importieren")
                    },
                    move || import(active),
                );
                if stored {
                    if !active || state == "blocked" {
                        form = form.secondary(enable(), || confirm("enable"))
                    }
                    form = form.secondary(probe(), || confirm("probe"));
                    let action = if active { "disable" } else { "delete" };
                    form = form.secondary(title(action), move || confirm(action));
                }
            }
            form.show(|_| vpn())
        },
    )
}

fn title(action: &str) -> &'static str {
    match action {
        "disable" => tr("VPN deaktivieren"),
        "delete" => tr("Profil löschen"),
        "probe" => probe(),
        _ => enable(),
    }
}

fn warning() -> &'static str {
    tr(
        "Der Tunnel schützt den ausgehenden Verkehr und sperrt ihn bei Ausfall. Prüfe vorher die Erreichbarkeit von SSH und SSO.",
    )
}

fn confirm(action: &'static str) {
    let info = match action {
        "disable" => tr(
            "Zentrale und lokale VMs verbinden sich anschließend direkt. Der Schutz bei Tunnelausfall endet sofort.",
        ),
        "delete" => tr("Das gespeicherte Profil und seine Schlüssel werden gelöscht."),
        "probe" => tr("Gespeichertes Profil prüfen. Die Einstellungen bleiben unverändert."),
        _ => warning(),
    };
    Form::new(title(action), title(action), CHANGE, json!({}))
        .note(info)
        .on_dismiss(vpn)
        .execute(move |_, _| change(action, None), |_| vpn());
}

async fn change(action: &str, profile: Option<String>) -> Result<Submitted, String> {
    let mut args = json!({"action":action});
    if let Some(value) = profile {
        args["profile"] = Value::String(value)
    }
    let result = post(CHANGE, args).await.map_err(|e| match e.as_str() {
        "invalid WireGuard profile" => {
            tr("Ungültiges Profil. Prüfe Schlüssel, Adressen, DNS und Endpunkt.").to_owned()
        }
        "WireGuard handshake timed out" => {
            tr("Der VPN-Server hat nicht rechtzeitig geantwortet. Prüfe Endpunkt und Schlüssel.")
                .to_owned()
        }
        "WireGuard network configuration failed" => {
            tr("Prüfe WireGuard, nftables und Container-Rechte.").to_owned()
        }
        _ => e,
    })?;
    if action == "probe" {
        Ok(Submitted::Status(format!(
            "{} · {}",
            tr("Handshake erfolgreich"),
            text(&result["configureVpn"], "endpoint")
        )))
    } else {
        Ok(Submitted::Finish(result))
    }
}

// Do not write a profile to a form field, an application draft, or storage.
// A new selection always discards the previous one, including on size errors.
#[derive(Clone)]
enum Profile {
    File(File),
    Paste(String),
}

fn import(active: bool) {
    let form=Form::new(tr("WireGuard-Profil importieren"),if active {tr("VPN wechseln")}else{enable()},CHANGE,json!({}))
        .note(tr("Ein Peer mit numerischem Endpunkt, DNS und Standardroute. Gespeicherte Profile werden verschlüsselt."))
        .note(warning()).on_dismiss(vpn);
    let picker: HtmlInputElement = append(
        &append(&form.controls, "label", tr("WireGuard-Datei")),
        "input",
        "",
    )
    .unchecked_into();
    picker.set_type("file");
    picker.set_accept(".conf,text/plain");
    let paste: HtmlTextAreaElement = append(
        &append(&form.controls, "label", tr("Profiltext einfügen")),
        "textarea",
        "",
    )
    .unchecked_into();
    paste.set_read_only(true);
    paste.set_spellcheck(false);
    paste.set_placeholder("[Interface] …");
    let profile = Rc::new(RefCell::new(None));
    let select = {
        let profile = profile.clone();
        let paste = paste.clone();
        Rc::new(move |source: Profile| {
            forms::clear_feedback();
            let size = match &source {
                Profile::File(file) => file.size() as usize,
                Profile::Paste(s) => s.len(),
            };
            let valid = (1..=LIMIT).contains(&size);
            profile.replace(valid.then_some(source));
            paste.set_placeholder(if valid {
                tr("Profil eingelesen · Schlüssel verborgen")
            } else {
                "[Interface] …"
            });
            if size > LIMIT {
                forms::element("problem")
                    .set_text_content(Some(tr("Das Profil darf höchstens 16 KiB groß sein.")))
            }
        })
    };
    let choose = select.clone();
    let pick = Closure::<dyn Fn(web_sys::Event)>::new(move |event: web_sys::Event| {
        let input: HtmlInputElement = event.target().unwrap().unchecked_into();
        if let Some(file) = input.files().and_then(|list| list.item(0)) {
            choose(Profile::File(file))
        }
        input.set_value("");
    });
    picker.set_onchange(Some(pick.into_js_value().unchecked_ref()));
    let pasted = Closure::<dyn Fn(ClipboardEvent)>::new(move |e: ClipboardEvent| {
        e.prevent_default();
        select(Profile::Paste(
            e.clipboard_data()
                .and_then(|v| v.get_data("text/plain").ok())
                .unwrap_or_default(),
        ))
    });
    paste.set_onpaste(Some(pasted.into_js_value().unchecked_ref()));
    let actions = append(&form.controls, "div", "");
    actions.set_class_name("actions");
    Form::action(&actions, probe(), "probe");
    if !active {
        Form::action(&actions, tr("Nur speichern"), "save");
    }
    form.execute(
        move |_, action| {
            let source = profile.borrow().clone();
            async move {
                let invalid = tr("Bitte ein Profil bis 16 KiB auswählen.");
                let data = match source.ok_or(invalid)? {
                    Profile::File(file) => JsFuture::from(file.text())
                        .await
                        .ok()
                        .and_then(|v| v.as_string())
                        .ok_or(invalid)?,
                    Profile::Paste(data) => data,
                };
                if data.trim().is_empty() || data.len() > LIMIT {
                    return Err(invalid.into());
                }
                change(
                    if action.is_empty() { "enable" } else { &action },
                    Some(data),
                )
                .await
            }
        },
        |_| vpn(),
    );
}
