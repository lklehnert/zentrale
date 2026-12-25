use super::*;
use crate::browser::post;
use forms::{Submitted, append};
use std::cell::RefCell;
use wasm_bindgen_futures::JsFuture;
use web_sys::{ClipboardEvent, File, HtmlInputElement, HtmlTextAreaElement};

const CHANGE: &str = "mutation($action:String!,$profile:String){configureVpn(action:$action,profile:$profile){state endpoint}}";
const LIMIT: usize = 16 * 1024;

fn probe() -> &'static str {
    label("Verbindung testen", "Test connection")
}
fn enable() -> &'static str {
    label("VPN aktivieren", "Enable VPN")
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
                "active" => label("Tunnel aktiv", "Tunnel active"),
                "off" => label(
                    "VPN aus · direkte Verbindung",
                    "VPN off · direct connection",
                ),
                "legacy" => label(
                    "Externes Profil aktiv. Zur Verwaltung den Profil-Mount entfernen.",
                    "An external profile is active. Remove the profile mount to manage it here.",
                ),
                "blocked" => label(
                    "Verkehr gesperrt. VPN erneut aktivieren oder deaktivieren.",
                    "Traffic blocked. Reactivate the tunnel or disable the VPN.",
                ),
                _ => label(
                    "Die VPN-Steuerung ist nicht verfügbar.",
                    "VPN controls are unavailable.",
                ),
            };
            let mut form=Form::new("WireGuard",label("Status aktualisieren","Refresh status"),"",json!({}))
            .note(label("Gilt für die gesamte Zentrale und lokale VMs. Fernmaschinen nutzen ihr eigenes Netzwerk. Explizite Ausnahmen für SSO und Freigaben bleiben direkt erreichbar.",
            "Applies to Zentrale and local VMs. Remote machines use their own network. Explicit SSO and share exceptions remain direct."));
            append(&form.controls, "strong", status);
            for (key, name) in [
                ("endpoint", label("Endpunkt", "Endpoint")),
                ("addresses", label("Tunneladressen", "Tunnel addresses")),
                ("dns", "DNS"),
                (
                    "lastHandshake",
                    label("Letzter Handshake", "Last handshake"),
                ),
            ] {
                let value = text(s, key);
                if key == "lastHandshake" && active && value.is_empty() {
                    form = form.note(label("Noch kein Handshake", "No handshake yet"))
                } else if !value.is_empty() {
                    form = form.note(&format!("{name} · {value}"))
                }
            }
            if s["available"] == true {
                form = form.secondary(
                    if stored {
                        label("Profil wechseln", "Replace profile")
                    } else {
                        label("Profil importieren", "Import profile")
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
        "disable" => label("VPN deaktivieren", "Disable VPN"),
        "delete" => label("Profil löschen", "Delete profile"),
        "probe" => probe(),
        _ => enable(),
    }
}

fn warning() -> &'static str {
    label(
        "Der Tunnel schützt den ausgehenden Verkehr und sperrt ihn bei Ausfall. Prüfe vorher die Erreichbarkeit von SSH und SSO.",
        "The tunnel blocks outbound traffic on failure. Check access to SSH and SSO first.",
    )
}

fn confirm(action: &'static str) {
    let info = match action {
        "disable" => label(
            "Zentrale und lokale VMs verbinden sich anschließend direkt. Der Schutz bei Tunnelausfall endet sofort.",
            "Zentrale and local VMs will connect directly. The kill switch will turn off immediately.",
        ),
        "delete" => label(
            "Das gespeicherte Profil und seine Schlüssel werden gelöscht.",
            "This deletes the saved profile and its keys.",
        ),
        "probe" => label(
            "Gespeichertes Profil prüfen. Die Einstellungen bleiben unverändert.",
            "Test the saved profile without changing settings.",
        ),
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
        "invalid WireGuard profile" => label(
            "Ungültiges Profil. Prüfe Schlüssel, Adressen, DNS und Endpunkt.",
            "Invalid profile. Check keys, addresses, DNS and endpoint.",
        )
        .to_owned(),
        "WireGuard handshake timed out" => label(
            "Der VPN-Server hat nicht rechtzeitig geantwortet. Prüfe Endpunkt und Schlüssel.",
            "The VPN server timed out. Check the endpoint and keys.",
        )
        .to_owned(),
        "WireGuard network configuration failed" => label(
            "Prüfe WireGuard, nftables und Container-Rechte.",
            "Check WireGuard, nftables and container permissions.",
        )
        .to_owned(),
        _ => e,
    })?;
    if action == "probe" {
        Ok(Submitted::Status(format!(
            "{} · {}",
            label("Handshake erfolgreich", "Handshake successful"),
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
    let form=Form::new(label("WireGuard-Profil importieren","Import WireGuard profile"),if active {label("VPN wechseln","Switch VPN")}else{enable()},CHANGE,json!({}))
        .note(label("Ein Peer mit numerischem Endpunkt, DNS und Standardroute. Gespeicherte Profile werden verschlüsselt.",
        "Include one peer with a numeric endpoint, DNS and a default route. Stored profiles are encrypted."))
        .note(warning()).on_dismiss(vpn);
    let picker: HtmlInputElement = append(
        &append(
            &form.controls,
            "label",
            label("WireGuard-Datei", "WireGuard file"),
        ),
        "input",
        "",
    )
    .unchecked_into();
    picker.set_type("file");
    picker.set_accept(".conf,text/plain");
    let paste: HtmlTextAreaElement = append(
        &append(
            &form.controls,
            "label",
            label("Profiltext einfügen", "Paste profile text"),
        ),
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
                label(
                    "Profil eingelesen · Schlüssel verborgen",
                    "Profile loaded · keys hidden",
                )
            } else {
                "[Interface] …"
            });
            if size > LIMIT {
                forms::element("problem").set_text_content(Some(label(
                    "Das Profil darf höchstens 16 KiB groß sein.",
                    "Maximum profile size is 16 KiB.",
                )))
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
        Form::action(&actions, label("Nur speichern", "Save only"), "save");
    }
    form.execute(
        move |_, action| {
            let source = profile.borrow().clone();
            async move {
                let invalid = label(
                    "Bitte ein Profil bis 16 KiB auswählen.",
                    "Select a profile of up to 16 KiB.",
                );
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
