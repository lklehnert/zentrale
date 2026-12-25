//! OAuth client secrets and personal tokens belong only to their own form.
//! Switching methods replaces the form and drops the unsaved credential.
use super::{Form, forms, login, tr};
use forms::{append, element, load, text};
use serde_json::{Value, json};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{HtmlElement, HtmlInputElement};

const STATUS: &str = "{huggingFaceConnection{connected userName authMode oauthClientId oauthConfigured oauthConfidential oauthDatasetWrite login{id authorizationUrl}}}";
const CONFIGURE: &str = "mutation($value:HuggingFaceOAuthConfigInput!){configureHuggingFaceOAuth(value:$value){oauthConfigured}}";
const CONNECT: &str = "mutation($token:String!){connectHuggingFace(token:$token){connected}}";

pub(super) fn open(method: &'static str) {
    load(STATUS, json!({}), move |data| {
        let account = &data["huggingFaceConnection"];
        let oauth = method == "oauth"
            || method == "configure"
            || method.is_empty() && account["oauthConfigured"] == true;
        show(account, oauth, method == "configure")
    });
}

fn show(account: &Value, oauth: bool, configure: bool) {
    let connected = account["connected"] == true;
    let title = tr("Hugging Face verbinden");
    let mut form = if oauth && !configure && account["oauthConfigured"] == true {
        Form::new(title, tr("Fertig"), "", json!({}))
    } else if oauth {
        Form::new(
            title,
            tr("OAuth-App speichern"),
            CONFIGURE,
            json!({"value":{"clientSecret":""}}),
        )
    } else {
        Form::new(
            title,
            if connected {
                tr("Token ersetzen")
            } else {
                tr("Verbinden")
            },
            CONNECT,
            json!({}),
        )
    };
    let tabs = append(&form.controls, "div", "");
    tabs.set_class_name("actions");
    tabs.set_attribute("role", "tablist").unwrap();
    for (name, mode) in [("Access Token", false), (tr("Browser-Anmeldung"), true)] {
        let saved = account.clone();
        let tab = Form::button(&tabs, name, move || {
            if oauth != mode {
                forms::close();
                show(&saved, mode, false)
            }
        });
        tab.set_attribute("role", "tab").unwrap();
        tab.set_attribute(
            "aria-selected",
            if mode == oauth { "true" } else { "false" },
        )
        .unwrap();
    }
    if connected {
        let user = text(account, "userName");
        let via = if account["authMode"] == "oauth" {
            tr("Über OAuth verbunden")
        } else {
            tr("Verbunden")
        };
        form = form
            .note(&format!("{user} · {via}"))
            .secondary(tr("Trennen"), disconnect);
    }
    if oauth {
        browser(form, account, configure);
    } else {
        form.note(tr("Verwende einen eingeschränkten Token für die gewünschten Repositories. Er bleibt bei Zentrale. Gated-Datensätze musst du bei Hugging Face beantragen."))
            .link(tr("Token bei Hugging Face erstellen oder widerrufen"), "https://huggingface.co/settings/tokens")
            .field("token",tr("Hugging-Face-Token"),"password","").save()
    }
}
pub(super) fn disconnect() {
    Form::new(
        tr("Hugging Face trennen?"),
        tr("Trennen"),
        "mutation{disconnectHuggingFace}",
        json!({}),
    )
    .save()
}

fn browser(mut form: Form, account: &Value, configure: bool) {
    let configured = account["oauthConfigured"] == true;
    let login = &account["login"];
    let pending = !text(login, "id").is_empty();
    let redirect = login::callback();
    let callback = redirect.clone();
    let start = Form::button(
        &form.controls,
        if pending {
            tr("Anmeldung neu starten")
        } else {
            tr("Mit Hugging Face anmelden")
        },
        move || {
            forms::close();
            load(
                "mutation($redirectUri:String!){beginHuggingFaceLogin(redirectUri:$redirectUri){id}}",
                json!({"redirectUri":callback}),
                |_| open("oauth"),
            )
        },
    );
    start.set_disabled(!configured);
    if pending {
        let current = login["id"].clone();
        if !configure {
            crate::watch::subscribe(
                STATUS,
                json!({}),
                move |result| {
                    if let Some(reason) = result["errors"][0]["message"].as_str() {
                        element("problem").set_text_content(Some(reason));
                    } else if let next = &result["data"]["huggingFaceConnection"]
                        && next.is_object()
                        && next["login"]["id"] != current
                    {
                        forms::close();
                        show(next, true, false);
                    }
                },
                || {},
            );
        }
        let id = login["id"].clone();
        form = form
            .link(
                tr("Hugging-Face-Anmeldung öffnen"),
                text(login, "authorizationUrl"),
            )
            .secondary(tr("Abbrechen"), move || {
                load(
                    "mutation($id:String!){endHuggingFaceLogin(id:$id)}",
                    json!({"id":id}),
                    |_| open("oauth"),
                )
            });
    }
    element("dismiss").set_text_content(Some(tr("Schließen")));
    form=form.note(tr("OAuth erlaubt Profil- und Lesezugriff. Für einzelne Repositories kannst du einen Token genauer einschränken."));
    if configured && !configure {
        form.secondary(tr("OAuth-App konfigurieren"), || open("configure"))
            .show(|_| {});
        return;
    }
    let public = account["oauthConfidential"] != true;
    let form = form
        .link(
            tr("OAuth-App bei Hugging Face registrieren"),
            "https://huggingface.co/settings/applications/new",
        )
        .readonly(tr("Callback-URL der OAuth-App"), &redirect)
        .field(
            "value.clientId",
            tr("Hugging-Face-OAuth-Client-ID"),
            "blank",
            text(account, "oauthClientId"),
        )
        .check(
            "value.publicClient",
            tr("Öffentliche OAuth-App ohne Client-Secret"),
            public,
        )
        .field(
            "value.clientSecret",
            tr("Hugging-Face-OAuth-Client-Secret"),
            "password?",
            "",
        )
        .check(
            "value.datasetWrite",
            tr("Dataset-Uploads erlauben"),
            account["oauthDatasetWrite"] == true,
        )
        .note(tr(
            "Für Uploads write-repos und contribute-repos aktivieren und erneut anmelden.",
        ));
    let secret: HtmlInputElement = form.control("value.clientSecret");
    let checkbox: HtmlInputElement = form.control("value.publicClient");
    let toggle = move |public| {
        if public {
            secret.set_value("")
        }
        secret.set_disabled(public);
        secret
            .parent_element()
            .unwrap()
            .unchecked_into::<HtmlElement>()
            .set_hidden(public);
    };
    toggle(public);
    let change = Closure::<dyn Fn(web_sys::Event)>::new(move |e: web_sys::Event| {
        toggle(
            e.target()
                .unwrap()
                .unchecked_into::<HtmlInputElement>()
                .checked(),
        )
    });
    checkbox.set_onchange(Some(change.into_js_value().unchecked_ref()));
    let form = if configured {
        form.note(tr("Ein leeres Secret behält das bisherige Secret derselben Client-ID. Der Wechsel der App trennt die OAuth-Verbindung. Eine leere Client-ID deaktiviert OAuth. Ein Token bleibt gültig."))
    } else {
        form
    };
    form.show(|_| open("configure"))
}
