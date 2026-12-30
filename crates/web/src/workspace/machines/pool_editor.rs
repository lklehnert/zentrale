use super::*;
use wasm_bindgen_futures::spawn_local;
use web_sys::{Element, HtmlTextAreaElement};

pub(super) fn open(data: &Value, owner: &str, pool: &Value) {
    let keys = rows(data, "sshKeys").to_vec();
    let members: Vec<_> = rows(data, "machines")
        .iter()
        .filter(|machine| machine["jumpHostOnly"] != true)
        .map(|machine| {
            (
                text(machine, "name").to_owned(),
                text(machine, "id").to_owned(),
            )
        })
        .collect();
    let owner = owner.to_owned();
    let Some(id) = pool["id"].as_str() else {
        let id = match receipt_id() {
            Ok(id) => id,
            Err(why) => return inspect("Pool", &why),
        };
        return show(
            id,
            &owner,
            keys,
            &members,
            &json!({"yaml":"name: \"\"\nmember_ids: []\n"}),
        );
    };
    let id = id.to_owned();
    load("poolConfiguration", json!({"id":id}), move |data| {
        show(id, &owner, keys, &members, &data["poolConfiguration"]);
    });
}

fn show(id: String, owner: &str, keys: Vec<Value>, members: &[(String, String)], config: &Value) {
    forms::detail(|| {
        let selected = &config["keyId"];
        let mut options = vec![(
            tr("SSH-Schlüssel der Maschinen verwenden").to_owned(),
            Value::Null,
        )];
        if !selected.is_null() && !keys.iter().any(|key| key["id"] == *selected) {
            options.push((
                tr("Importierten SSH-Schlüssel beibehalten").into(),
                selected.clone(),
            ));
        }
        options.extend(keys.iter().map(|key| {
            let name = text(key, "name");
            let fingerprint = text(key, "fingerprint");
            (
                if name.is_empty() {
                    fingerprint.to_owned()
                } else {
                    format!("{name}, {fingerprint}")
                },
                key["id"].clone(),
            )
        }));
        let form = Form::new(
            tr("Pool-Konfiguration"),
            tr("Speichern"),
            "savePool",
            json!({"input":{"id":id,"ownerId":owner}}),
        )
        .select("input.keyId", tr("SSH-Schlüssel"), options, selected)
        .note(tr(
            "Verwende member_ids für vorhandene Maschinen oder machines für eigene SSH-Ziele.",
        ));
        if !members.is_empty() {
            let disclosure = forms::append(&form.controls, "details", "");
            disclosure.set_class_name("pool-machine-ids");
            forms::append(&disclosure, "summary", tr("Verfügbare Maschinen-IDs"));
            let list = forms::append(&disclosure, "ul", "");
            for (name, id) in members {
                let entry = forms::append(&list, "li", &format!("{name} · "));
                forms::append(&entry, "code", id);
            }
        }
        let form = form.multiline("input.yaml", tr("YAML-Konfiguration"), text(config, "yaml"));
        let source: HtmlTextAreaElement = form.control("input.yaml");
        let host = forms::append(&form.controls, "div", "");
        host.set_class_name("pool-config-editor");
        host.set_attribute("data-dom-editor", "").unwrap();
        host.set_attribute("hidden", "").unwrap();
        form.save();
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
