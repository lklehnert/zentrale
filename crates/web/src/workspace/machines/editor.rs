//! A document owns its targets. Only public client keys leave the server.
use super::*;
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, HtmlTextAreaElement};

const EXAMPLE: &str = r#"machines:
  - id: gateway
    host: gateway.example.org
    user: ssh
    jump_host_only: true
    known_hosts: |
      gateway.example.org ssh-ed25519 AAAA…
  - id: worker
    host: worker.internal
    user: runner
    jumps: [gateway]
    known_hosts: |
      worker.internal ssh-ed25519 AAAA…"#;

// A new machine is appended to the document. For a pool the response has one key.
fn saved_keys(data: &Value, query: &str) {
    let saved = Form::new(
        tr("Konfiguration gespeichert"),
        tr("Schließen"),
        "",
        json!({}),
    );
    if let Some(key) = rows(&data[query], "keys").last() {
        public_keys(&saved.controls, std::slice::from_ref(key));
    }
    saved.save();
}

pub(in crate::workspace) fn add_machine(personal: bool) {
    load(
        "machineConfiguration",
        json!({"personal":personal}),
        move |data| {
            let config = &data["machineConfiguration"];
            let query = "saveMachineConfiguration";
            let args = json!({"personal":personal,"revision":config["revision"]});
            let help = tr(
                "Den geprüften Eintrag aus known_hosts kannst du vor der ersten Verbindung nachtragen.",
            );
            Form::new(tr("Maschine hinzufügen"), tr("Speichern"), query, args)
                .field("appendMachine.id", tr("Maschinen-ID"), "text", "")
                .field(
                    "appendMachine.name",
                    tr("Anzeigename (optional)"),
                    "blank",
                    "",
                )
                .field("appendMachine.host", tr("Host oder IP-Adresse"), "text", "")
                .field("appendMachine.user", tr("SSH-Benutzer"), "text", "")
                .field("appendMachine.port", tr("SSH-Port"), "number", "22")
                .field(
                    "appendMachine.known_hosts",
                    tr("Geprüfter Hostschlüssel (optional)"),
                    "blank",
                    "",
                )
                .placeholder("appendMachine.id", "dev-01")
                .placeholder("appendMachine.name", tr("Entwicklungsserver"))
                .placeholder("appendMachine.host", "dev.example.org")
                .placeholder("appendMachine.user", "alex")
                .placeholder("appendMachine.known_hosts", "dev.example.org ssh-ed25519 …")
                .note(help)
                .prepare(|args| {
                    let machine = &mut args["appendMachine"];
                    if text(machine, "name").is_empty() {
                        machine["name"] = machine["id"].clone();
                    }
                    Ok(())
                })
                .show(move |data| saved_keys(&data, query));
        },
    );
}

pub(in crate::workspace) fn add_pool(data: &Value, personal: bool) {
    let options = rows(data, "machines")
        .iter()
        .filter(|machine| machine["jumpHostOnly"] != true)
        .map(|machine| (text(machine, "name").to_owned(), machine["id"].clone()));
    let query = "savePoolConfiguration";
    Form::new(
        tr("Pool hinzufügen"),
        tr("Speichern"),
        query,
        json!({"personal":personal}),
    )
    .field("pool.id", tr("Pool-ID"), "text", "")
    .field("pool.name", tr("Anzeigename (optional)"), "blank", "")
    .placeholder("pool.id", "build")
    .placeholder("pool.name", "Build-Pool")
    .note(tr("Maschinen auswählen"))
    .checks("members", options, &[])
    .prepare(|args| {
        if rows(args, "members").is_empty() {
            return Err(tr("Für einen Pool brauchst du mindestens eine Maschine.").into());
        }
        let mut pool = args["pool"].take();
        if text(&pool, "name").is_empty() {
            pool["name"] = pool["id"].clone();
        }
        let members = args["members"].take();
        // Quoted JSON scalars and arrays are valid YAML, even for names with punctuation.
        args["yaml"] = format!(
            "id: {}\nname: {}\nmember_ids: {members}\n",
            pool["id"], pool["name"]
        )
        .into();
        Ok(())
    })
    .show(move |data| saved_keys(&data, query));
}

pub(in crate::workspace) fn machines(personal: bool) {
    load(
        "machineConfiguration",
        json!({"personal":personal}),
        move |data| {
            show(personal, None, &[], &data["machineConfiguration"]);
        },
    );
}

pub(in crate::workspace) fn pool(data: &Value, personal: bool, id: &str) {
    let members = rows(data, "machines")
        .iter()
        .filter(|m| m["jumpHostOnly"] != true)
        .map(|m| (text(m, "name").to_owned(), text(m, "id").to_owned()))
        .collect::<Vec<_>>();
    if id.is_empty() {
        return show(
            personal,
            Some(""),
            &members,
            &json!({
                "yaml":"id: \nname: \nmember_ids: []\n# known_hosts: |\n#   @cert-authority *.internal ssh-ed25519 AAAA…\n"
            }),
        );
    }
    let id = id.to_owned();
    load("managedPoolConfiguration", json!({"id":id}), move |data| {
        show(
            personal,
            Some(&id),
            &members,
            &data["managedPoolConfiguration"],
        );
    });
}

fn public_keys(parent: &Element, keys: &[Value]) {
    if keys.is_empty() {
        forms::append(
            parent,
            "p",
            tr("Nach dem Speichern stehen hier die öffentlichen SSH-Schlüssel bereit."),
        );
        return;
    }
    forms::append(parent, "h3", tr("Öffentliche SSH-Schlüssel"));
    forms::append(
        parent,
        "p",
        tr("Füge pro Ziel einen der beiden Schlüssel in ~/.ssh/authorized_keys ein."),
    );
    for target in keys {
        let (name, actions) = settings::list_row(parent);
        let id = text(target, "id");
        let label = text(target, "name");
        forms::append(&name, "strong", label);
        if label != id {
            forms::append(&name, "code", id);
        }
        let details = forms::append(&name, "details", "");
        forms::append(&details, "summary", tr("Schlüssel anzeigen"));
        for (field, title) in [
            ("postQuantum", tr("Post-Quantum kopieren")),
            ("compatible", tr("Kompatiblen Schlüssel kopieren")),
        ] {
            let public = text(&target["sshKeys"], field);
            forms::copy(&actions, title, public);
            forms::append(&details, "code", public).set_class_name("public-ssh-key");
        }
    }
}

fn show(personal: bool, pool: Option<&str>, members: &[(String, String)], config: &Value) {
    forms::detail(|| {
        let (title, mutation, help) = if pool.is_some() {
            (
                tr("Pool-Konfiguration"),
                "savePoolConfiguration",
                tr(
                    "Verwende member_ids für vorhandene Maschinen oder machines für eigene SSH-Ziele.",
                ),
            )
        } else {
            (
                tr("Maschinen-Konfiguration"),
                "saveMachineConfiguration",
                tr(
                    "Die ID behält den Schlüssel bei. Entfernte Einträge löschen die zugehörigen Schlüssel und lösen die Zuordnung zu Chats.",
                ),
            )
        };
        let form = Form::new(
            title,
            tr("Speichern"),
            mutation,
            json!({"id":pool,"personal":personal,"revision":config["revision"]}),
        )
        .note(help);
        let details = forms::append(&form.controls, "details", "");
        details.set_class_name("pool-machine-ids");
        if pool.is_some() {
            forms::append(&details, "summary", tr("Maschinen-IDs und Hostschlüssel"));
            forms::append(
                &details,
                "p",
                tr(
                    "Unter known_hosts stehen OpenSSH-Hostschlüssel oder @cert-authority-Einträge für den Pool.",
                ),
            );
            let list = forms::append(&details, "ul", "");
            for (name, id) in members {
                let entry = forms::append(&list, "li", &format!("{name} · "));
                forms::append(&entry, "code", id);
            }
        } else {
            forms::append(
                &details,
                "summary",
                tr("Beispiel mit Jump-Host und Hostschlüsseln"),
            );
            forms::append(&details, "pre", EXAMPLE);
        }
        let form = form.multiline("yaml", tr("YAML-Konfiguration"), text(config, "yaml"));
        let source: HtmlTextAreaElement = form.control("yaml");
        let host = forms::append(&form.controls, "div", "");
        host.set_class_name("pool-config-editor");
        host.set_attribute("data-dom-editor", "").unwrap();
        host.set_attribute("hidden", "").unwrap();
        let keys = rows(config, "keys");
        public_keys(&form.controls, keys);
        let prior: Vec<_> = keys.iter().map(|k| k["id"].clone()).collect();
        let confirmation = Rc::new(std::cell::RefCell::new(Value::Null));
        form.execute(move |mut args, _| {
            let confirmation = confirmation.clone();
            async move {
                let pending = confirmation.take();
                if pending["yaml"] == args["yaml"] {
                    args["confirmRemoval"] = pending["ids"].clone();
                }
                let reply = crate::browser::post(mutation, args.clone()).await?;
                if let Some(ids) = reply[mutation]["remove"].as_array() {
                    let names = ids.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
                    confirmation.replace(json!({"yaml":args["yaml"],"ids":ids}));
                    return Ok(forms::Submitted::Status(format!("{} {}. {}", tr("Zum Löschen vorgemerkt"), names, tr("Erneut speichern, um diese Maschinen und ihre Schlüssel endgültig zu löschen."))));
                }
                Ok(forms::Submitted::Finish(reply))
            }
        }, move |response| {
            let keys = rows(&response[mutation], "keys");
            if keys.iter().any(|k| !prior.contains(&k["id"])) {
                let saved = Form::new(
                    tr("Konfiguration gespeichert"),
                    tr("Schließen"),
                    "",
                    json!({}),
                );
                public_keys(&saved.controls, keys);
                saved.save();
            }
        });
        let display = crate::appearance::current();
        spawn_local(async move {
            if editor(&host, &source, display.dark(), tr("YAML-Konfiguration"))
                .await
                .is_err()
                && host.is_connected()
            {
                forms::element("feedback").set_text_content(Some(tr(
                    "Monaco konnte nicht geladen werden. Die YAML-Konfiguration kann als Text bearbeitet werden.",
                )));
            }
        });
    });
}

#[wasm_bindgen(inline_js = r#"
export async function editor(host, source, dark, label) {
    const { mountPoolEditor } = await import("/pool-editor.js");
    if (host.isConnected) await mountPoolEditor(host, source, dark, label);
}
"#)]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn editor(
        host: &Element,
        source: &HtmlTextAreaElement,
        dark: bool,
        label: &str,
    ) -> Result<JsValue, JsValue>;
}
