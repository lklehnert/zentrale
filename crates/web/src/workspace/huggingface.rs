//! OAuth client secrets and personal tokens belong only to their own form.
//! Switching methods replaces the form and drops the unsaved credential.
use super::{Form, forms, login};
use crate::browser::label;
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
    let title = label("Hugging Face verbinden", "Connect Hugging Face");
    let mut form = if oauth && !configure && account["oauthConfigured"] == true {
        Form::new(title, label("Fertig", "Done"), "", json!({}))
    } else if oauth {
        Form::new(
            title,
            label("OAuth-App speichern", "Save OAuth app"),
            CONFIGURE,
            json!({"value":{"clientSecret":""}}),
        )
    } else {
        Form::new(
            title,
            if connected {
                label("Token ersetzen", "Replace token")
            } else {
                label("Verbinden", "Connect")
            },
            CONNECT,
            json!({}),
        )
    };
    let tabs = append(&form.controls, "div", "");
    tabs.set_class_name("actions");
    tabs.set_attribute("role", "tablist").unwrap();
    for (name, mode) in [
        ("Access Token", false),
        (label("Browser-Anmeldung", "Browser sign-in"), true),
    ] {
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
            label("Über OAuth verbunden", "Connected through OAuth")
        } else {
            label("Verbunden", "Connected")
        };
        form = form
            .note(&format!("{user} · {via}"))
            .secondary(label("Trennen", "Disconnect"), disconnect);
    }
    if oauth {
        browser(form, account, configure);
    } else {
        form.note(label("Verwende einen eingeschränkten Token für die gewünschten Repositories. Er bleibt bei Zentrale. Gated-Datensätze musst du bei Hugging Face beantragen.","Use a fine-grained token for the selected repositories. The token stays in Zentrale. Request gated datasets at Hugging Face."))
            .link(label("Token bei Hugging Face erstellen oder widerrufen","Create or revoke a token at Hugging Face"), "https://huggingface.co/settings/tokens")
            .field("token",label("Hugging-Face-Token","Hugging Face token"),"password","").save()
    }
}
pub(super) fn disconnect() {
    Form::new(
        label("Hugging Face trennen?", "Disconnect Hugging Face?"),
        label("Trennen", "Disconnect"),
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
            label("Anmeldung neu starten", "Restart sign-in")
        } else {
            label("Mit Hugging Face anmelden", "Sign in with Hugging Face")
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
                label("Hugging-Face-Anmeldung öffnen", "Open Hugging Face sign-in"),
                text(login, "authorizationUrl"),
            )
            .secondary(label("Abbrechen", "Cancel"), move || {
                load(
                    "mutation($id:String!){endHuggingFaceLogin(id:$id)}",
                    json!({"id":id}),
                    |_| open("oauth"),
                )
            });
    }
    element("dismiss").set_text_content(Some(label("Schließen", "Close")));
    form=form.note(label("OAuth erlaubt Profil- und Lesezugriff. Für einzelne Repositories kannst du einen Token genauer einschränken.","OAuth gives profile and read access. A token can limit access to individual repositories."));
    if configured && !configure {
        form.secondary(
            label("OAuth-App konfigurieren", "Configure OAuth app"),
            || open("configure"),
        )
        .show(|_| {});
        return;
    }
    let public = account["oauthConfidential"] != true;
    let form = form
        .link(
            label(
                "OAuth-App bei Hugging Face registrieren",
                "Register an OAuth app at Hugging Face",
            ),
            "https://huggingface.co/settings/applications/new",
        )
        .readonly(
            label("Callback-URL der OAuth-App", "OAuth app callback URL"),
            &redirect,
        )
        .field(
            "value.clientId",
            label(
                "Hugging-Face-OAuth-Client-ID",
                "Hugging Face OAuth client ID",
            ),
            "blank",
            text(account, "oauthClientId"),
        )
        .check(
            "value.publicClient",
            label(
                "Öffentliche OAuth-App ohne Client-Secret",
                "Public OAuth app without a client secret",
            ),
            public,
        )
        .field(
            "value.clientSecret",
            label(
                "Hugging-Face-OAuth-Client-Secret",
                "Hugging Face OAuth client secret",
            ),
            "password?",
            "",
        )
        .check(
            "value.datasetWrite",
            label("Dataset-Uploads erlauben", "Allow dataset uploads"),
            account["oauthDatasetWrite"] == true,
        )
        .note(label(
            "Für Uploads write-repos und contribute-repos aktivieren und erneut anmelden.",
            "For uploads enable write-repos and contribute-repos and sign in again.",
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
        form.note(label("Ein leeres Secret behält das bisherige Secret derselben Client-ID. Der Wechsel der App trennt die OAuth-Verbindung. Eine leere Client-ID deaktiviert OAuth. Ein Token bleibt gültig.","An empty secret keeps the existing one for the same client ID. Switching apps disconnects OAuth. Clear the client ID to disable OAuth. The token stays valid."))
    } else {
        form
    };
    form.show(|_| open("configure"))
}
