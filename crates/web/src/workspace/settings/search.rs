use super::*;
use forms::append;
use web_sys::{HtmlElement, HtmlInputElement, HtmlSelectElement};

// Switching service always destroys the unsaved key. Only the active service
// receives a credential. An empty field keeps the existing key.
impl Form {
    pub(in crate::workspace) fn search_service(self, state: &Value, private: bool) -> Self {
        let field = if private { "search" } else { "provider" };
        let default = if private {
            (tr("Aus"), "off")
        } else {
            (tr("Automatisch"), "auto")
        };
        let choices = [
            default,
            ("Tinfoil · TEE", "tinfoil"),
            ("Parallel · EU", "parallel"),
        ];
        let stored = |provider: &str| {
            if private {
                state[field] == provider
            } else {
                state[format!("{provider}KeySet")] == true
            }
        };
        let saved = [false, stored("tinfoil"), stored("parallel")];
        let mut form = self.select(field, tr("Suchanbieter"), pick(&choices), &state[field]);
        let select: HtmlSelectElement = form.control(field);
        let hint = append(&form.controls, "p", "");
        form = form.field("key", tr("API-Schlüssel"), "password?", "");
        let input: HtmlInputElement = form.control("key");
        let key: HtmlElement = input.parent_element().unwrap().unchecked_into();
        let keep: HtmlElement = append(
            &form.controls,
            "p",
            tr("Leer lassen, um den gespeicherten Wert zu behalten."),
        )
        .unchecked_into();
        let mut remove = Vec::new();
        if !private {
            for (index, field, title) in [
                (
                    1,
                    "removeTinfoil",
                    tr("Gespeicherten Tinfoil-Schlüssel löschen"),
                ),
                (
                    2,
                    "removeParallel",
                    tr("Gespeicherten Parallel-Schlüssel löschen"),
                ),
            ] {
                if saved[index] {
                    form = form.check(field, title, false);
                    remove.push((
                        index,
                        form.controls
                            .last_element_child()
                            .unwrap()
                            .unchecked_into::<HtmlElement>(),
                    ));
                }
            }
        }
        let update = move |index: usize| {
            let active = index == 1 || index == 2;
            input.set_value("");
            input.set_disabled(!active);
            input.set_required(active && !saved[index]);
            key.set_hidden(!active);
            keep.set_hidden(!saved[index]);
            for (i, row) in &remove {
                row.set_hidden(*i == index);
                let check: HtmlInputElement = row.last_element_child().unwrap().unchecked_into();
                check.set_checked(false);
            }
            hint.set_text_content(Some(match index {
                1 => tr("Verschlüsselt bis zur geprüften TEE. Exa erhält gefilterte Suchbegriffe, Context.dev die vollständigen URLs. Der Filter gilt nur für Suchbegriffe."),
                2 => tr("Parallel verarbeitet Anfragen und Seitenabrufe am EU-Endpunkt ohne Speicherung der Inhalte (ZDR). URLs können die EU verlassen."),
                _ if private=>tr("Die Websuche bleibt ausgeschaltet."),
                _ => tr("Nutzt die Modell-Websuche, sofern verfügbar. Andernfalls nutzt Zentrale die eingerichteten Suchdienste und ruft Webseiten direkt ab.")
            }));
        };
        update(select.selected_index() as usize);
        let change = Closure::<dyn Fn(web_sys::Event)>::new(move |e: web_sys::Event| {
            let select: HtmlSelectElement = e.target().unwrap().unchecked_into();
            if let Ok(index @ 0..=2) = usize::try_from(select.selected_index()) {
                update(index)
            }
        });
        select.set_onchange(Some(change.into_js_value().unchecked_ref()));
        form.prepare(|args| {
            let args = args.as_object_mut().unwrap();
            let key = args.remove("key");
            let key = key
                .as_ref()
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if args.contains_key("search") {
                if !key.is_empty() && args["search"] != "off" {
                    args.insert("key".into(), json!(key));
                }
            } else {
                for (provider, clear) in
                    [("tinfoil", "removeTinfoil"), ("parallel", "removeParallel")]
                {
                    let remove = args.remove(clear) == Some(Value::Bool(true));
                    if args["provider"] == provider {
                        if !key.is_empty() {
                            args.insert(format!("{provider}Key"), json!(key));
                        }
                    } else if remove {
                        args.insert(format!("{provider}Key"), json!(""));
                    }
                }
            }
            Ok(())
        })
    }
}
