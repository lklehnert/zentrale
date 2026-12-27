use super::*;
use crate::browser::{post, window};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{HtmlSelectElement, js_sys::Promise};
use zentrale_engine::provider::CHAT_PROVIDERS;

pub(super) fn button(form: &Form, args: Value, existing: bool) {
    let request = args.clone();
    let select = (!existing).then(|| form.control::<HtmlSelectElement>("preset"));
    let selected = move || {
        if let Some(select) = &select {
            CHAT_PROVIDERS
                .get(select.selected_index() as usize)
                .copied()
        } else {
            args["preset"]
                .as_str()
                .and_then(|kind| CHAT_PROVIDERS.iter().copied().find(|value| *value == kind))
        }
    };
    let supported = |kind| matches!(kind, Some("openrouter" | "tinfoil"));
    let provider = selected.clone();
    let button = Form::button(&form.controls, tr("Im Browser anmelden"), move || {
        if let Some(kind) = provider().filter(|kind| supported(Some(*kind))) {
            let mut args = request.clone();
            args["preset"] = kind.into();
            forms::close();
            load("beginProviderLogin", args, waiting);
        }
    });
    button.set_hidden(!supported(selected()));
    if !existing {
        let select = form.control::<HtmlSelectElement>("preset");
        let toggle = Closure::<dyn Fn()>::new(move || button.set_hidden(!supported(selected())));
        select.set_onchange(Some(toggle.into_js_value().unchecked_ref()));
    }
}

fn waiting(data: Value) {
    let login = &data["beginProviderLogin"];
    let id = login["id"].clone();
    let personal = login["personal"] == true;
    let mut form = Form::new(tr("Anbieter verbinden"), tr("Schließen"), "", json!({}))
        .note(tr("Melde dich beim Anbieter an und bestätige den Zugang. Kehre dann zu diesem Tab zurück."))
        .link(tr("Anmeldung öffnen"), text(login, "url"));
    if login["kind"] == "tinfoil" {
        form = form.note(tr("Eine erneute Anmeldung kann den bisherigen Tinfoil-Schlüssel desselben Kontos ersetzen."));
    }
    let panel = form.preview("output");
    let scope = forms::generation();
    spawn_local(async move {
        loop {
            let _ = JsFuture::from(Promise::new(&mut |resolve, _| {
                let _ =
                    window().set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 1000);
            }))
            .await;
            if scope != forms::generation() || !panel.is_connected() {
                return;
            }
            let result = post("finishProviderLogin", json!({"id":id})).await;
            if scope != forms::generation() || !panel.is_connected() {
                return;
            }
            match result {
                Ok(data) if data["finishProviderLogin"].is_object() => {
                    forms::close();
                    return models::discover(&data["finishProviderLogin"], personal);
                }
                Ok(_) => {}
                Err(error) => {
                    panel.set_text_content(Some(&error));
                    return;
                }
            }
        }
    });
}
