use super::login::provider as sign_in;
use super::*;
use forms::{load, rows, text};
use settings::pick;
use zentrale_engine::provider::hosted;
use zentrale_engine::provider::{PROFILES, Transport, profile};

const PROVIDERS:&str = "query($personal:Boolean!){
    providers(personal:$personal,limit:500){id kind name authMode baseUrl billingMode responsesTransport
    oauthClientId oauthProjectId modalModelId modelCount connected catalogStatus catalogError}}";
const SAVE: &str = "mutation($input:ProviderInput!){
    saveProvider(input:$input){id authMode connected}}";

pub(super) fn list(owner: String) {
    let personal = !owner.is_empty();
    load(PROVIDERS, json!({"personal":personal}), move |data| {
        let mut options = vec![("Anbieter hinzufügen".to_owned(), Value::Null)];
        for entry in rows(&data, "providers") {
            let name = text(entry, "name");
            let status = match text(entry, "catalogStatus") {
                "external" => "Werkzeuge".into(),
                "ready" => format!("{} Modelle", entry["modelCount"]),
                "error" => "Fehler".into(),
                _ if entry["connected"] == true => "Verbunden".into(),
                _ => "Einrichten".into(),
            };
            options.push((format!("{name} · {status}"), entry.clone()));
        }
        let title = if personal {
            "Meine Anbieter"
        } else {
            "Globale Anbieter"
        };
        Form::new(title, "Weiter", "", json!({})).choose("Verbindung", options, move |item| {
            if item.is_null() {
                edit(&owner, &json!({"kind":"openai","authMode":"api"}));
                return;
            }
            let mut options = pick(&[("Bearbeiten", "edit")]);
            if item["authMode"] != "api" {
                options.push(("Anmelden".into(), json!("login")))
            }
            if !hosted(text(&item, "kind")) {
                if item["connected"] == true && item["catalogStatus"] != "loading" {
                    options.push(("Modelle aktualisieren".into(), json!("refresh")));
                }
                options.push(("Modellfreigabe".into(), json!("policy")));
                if item["modelCount"].as_u64().unwrap_or_default() > 0 {
                    options.push((
                        tr("Kontextfenster und Preise", "Context window and pricing").into(),
                        json!("metadata"),
                    ));
                }
            }
            if item["connected"] == true || item["catalogStatus"] == "deploying" {
                options.push(("Trennen".into(), json!("disconnect")));
            }
            options.push(("Verbindung löschen".into(), json!("delete")));
            let mut form = Form::new(text(&item, "name"), "Weiter", "", json!({}));
            if !text(&item, "catalogError").is_empty() {
                form = form.note(text(&item, "catalogError"))
            }
            let account = owner.clone();
            form.choose("Aktion", options, move |op| {
                let args = json!({"id":item["id"]});
                match op.as_str() {
                    Some("login") => sign_in(item["id"].clone()),
                    Some("policy") => policy(item["id"].clone()),
                    Some("metadata") => {
                        models::choose(json!({"role":"metadata","providers":[item]}))
                    }
                    Some("disconnect") => Form::new(
                        "Verbindung trennen?",
                        "Trennen",
                        "mutation($id:String!){disconnectProvider(providerId:$id)}",
                        args,
                    )
                    .note(text(&item, "name"))
                    .save(),
                    Some("refresh") => Form::new(
                        "Modelle aktualisieren",
                        "Aktualisieren",
                        "mutation($id:String!){refreshModels(providerId:$id)}",
                        args,
                    )
                    .note(text(&item, "name"))
                    .save(),
                    Some("delete") => Form::new(
                        "Verbindung löschen?",
                        "Löschen",
                        "mutation($id:String!){deleteResource(kind:\"provider\",id:$id)}",
                        args,
                    )
                    .note(text(&item, "name"))
                    .save(),
                    _ => edit(&account, &item),
                }
            });
        })
    })
}

use crate::browser::{label as tr, post};
use forms::{Submitted, append, element};
use web_sys::{HtmlElement, HtmlInputElement, HtmlSelectElement};
const SETUP:&str="mutation($tokenId:String,$tokenSecret:String,$modelId:String,$personal:Boolean){
       setupModalHumanizer(tokenId:$tokenId,tokenSecret:$tokenSecret,modelId:$modelId,personal:$personal){id}}";

pub(super) fn policy(id: Value) {
    const QUERY: &str = "query($id:String!){modelPolicy(providerId:$id){restricted models}}";
    const SAVE: &str = "mutation($id:String!,$input:ModelPolicyInput!){
        saveModelPolicy(providerId:$id,input:$input){restricted}}";
    load(QUERY, json!({"id":id}), move |data| {
        let policy = &data["modelPolicy"];
        let ids = rows(policy, "models")
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        Form::new(
            tr("Modellfreigabe", "Model access"),
            tr("Speichern", "Save"),
            SAVE,
            json!({"id":id}),
        )
        .check(
            "input.restricted",
            tr(
                "Nur freigegebene Modelle verwenden",
                "Only use approved models",
            ),
            policy["restricted"] == true,
        )
        .multiline(
            "input.models",
            tr(
                "Modell-IDs aus dem Katalog, eine pro Zeile",
                "Catalog model IDs, one per line",
            ),
            &ids,
        )
        .prepare(|args| {
            let input = &mut args["input"];
            let models = if input["restricted"] == true {
                text(input, "models")
            } else {
                ""
            };
            input["models"] = Value::Array(
                models
                    .lines()
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(Value::from)
                    .collect(),
            );
            Ok(())
        })
        .save()
    })
}

fn guidance(id: &str) -> &'static str {
    match id {
        "redpill" => tr(
            "RedPill verschlüsselt bis zum attestierten Gateway. Nur verifizierte Phala-Modelle mit Zero Data Retention sind zugelassen. Prüfe bei RedPill, ob dein Schlüssel Guthaben oder ein Abo mit Mehrverbrauch nutzt.",
            "RedPill encrypts up to its attested gateway. Only verified Phala models with Zero Data Retention are allowed. Check whether your key uses credits or a subscription with overage charges.",
        ),
        "lebrel" => tr(
            "Direkt zum attestierten Lebrel-Modell verschlüsselt. Der Schlüssel nutzt auch das Uncensored-Kontingent deines Abos. Mehrverbrauch kann Guthaben kosten.",
            "Encrypted to the attested Lebrel model. This key also uses your Uncensored allowance. Extra usage may cost credits.",
        ),
        "nearai" => tr(
            "Verschlüsselt bis zum attestierten NEAR-Modell. Varianten mit „Abliterated“ findest du auch unter „Uncensored“.",
            "Encrypted to the attested NEAR model. Models marked Abliterated also appear under Uncensored.",
        ),
        "privatemode" => tr(
            "Das Privatemode-SDK prüft die Attestierung und verwendet einen hybriden Post-Quantum-Schlüsselaustausch.",
            "The Privatemode SDK verifies attestation and uses hybrid post-quantum key exchange.",
        ),
        "computecheap" => tr(
            "Compute Cheap rechnet nach API-Guthaben ab. Auch bei Uncensored-Modellen erhält der Anbieter die Inhalte über HTTPS ohne zusätzliche Ende-zu-Ende-Verschlüsselung.",
            "Compute Cheap uses API credits. The provider receives content over HTTPS without additional end-to-end encryption, including for Uncensored models.",
        ),
        "anthropic" => tr(
            "Verwende einen Anthropic-API-Schlüssel. Die Anmeldung mit einem Claude-Abo ist hier nicht möglich.",
            "Use an Anthropic API key. Claude subscription sign-in is unavailable here.",
        ),
        _ => "",
    }
}

// Rebuild only from non-secret fields. A key, token pair or OAuth secret
// entered for one connection can never follow a change of destination.
fn change(owner: &str, item: &Value, field: &'static str) -> JsValue {
    let owner = owner.to_owned();
    let item = item.clone();
    Closure::<dyn Fn(web_sys::Event)>::new(move |event: web_sys::Event| {
        let target = event.target().unwrap();
        let value = if let Some(input) = target.dyn_ref::<HtmlInputElement>() {
            input.value()
        } else {
            target.unchecked_into::<HtmlSelectElement>().value()
        };
        let mut next =
            json!({"kind":item["kind"],"authMode":"api","id":item["id"],"name":item["name"]});
        if let Ok(Some(input)) = element("controls").query_selector("[name='input.name']") {
            next["name"] = json!(input.unchecked_into::<HtmlInputElement>().value());
        }
        next[field] = json!(value);
        edit(&owner, &next);
        let selector = if field == "authMode" {
            "[name=authMode]:checked".into()
        } else {
            format!("[name={field}]")
        };
        if let Ok(Some(active)) = element("controls").query_selector(&selector) {
            let _ = active.unchecked_into::<HtmlElement>().focus();
        }
    })
    .into_js_value()
}

fn chooser(
    form: &Form,
    owner: &str,
    item: &Value,
    key: &'static str,
    caption: &str,
    options: impl IntoIterator<Item = (&'static str, &'static str)>,
    current: &str,
) {
    let select: HtmlSelectElement =
        append(&append(&form.controls, "label", caption), "select", "").unchecked_into();
    select.set_name(key);
    for (name, id) in options {
        append(&select, "option", name)
            .set_attribute("value", id)
            .unwrap()
    }
    select.set_value(current);
    select.set_onchange(Some(change(owner, item, key).unchecked_ref()));
}

pub(super) fn edit(owner: &str, item: &Value) {
    let Some(p) = profile(text(item, "kind")) else {
        return;
    };
    let auth = text(item, "authMode");
    let existing = !text(item, "id").is_empty();
    let modal = p.id == "modal";
    let managed_id = text(item, "modalModelId");
    let locked = !managed_id.is_empty();
    let address = text(item, "baseUrl");
    let mode = if !modal {
        ""
    } else if let Some(mode) = item["modalMode"].as_str() {
        mode
    } else if locked || address.is_empty() {
        "managed"
    } else if address.starts_with("modal://") {
        "native"
    } else {
        "proxy"
    };
    let managed = mode == "managed";
    let mut input =
        json!({"kind":p.id,"authMode":auth,"baseUrl":"","credential":"","billingMode":"metered"});
    if !owner.is_empty() {
        input["ownerId"] = json!(owner)
    }
    if existing {
        input["id"] = item["id"].clone()
    }
    let mut form = Form::new(
        tr("Provider konfigurieren", "Configure provider"),
        if managed {
            tr("Bereitstellen", "Deploy")
        } else {
            tr("Speichern", "Save")
        },
        if managed { SETUP } else { SAVE },
        if managed {
            if owner.is_empty() {
                json!({})
            } else {
                json!({"personal":true})
            }
        } else {
            json!({"input":input})
        },
    );
    form.controls
        .set_attribute("data-editor", "provider")
        .unwrap();
    if locked {
        form = form.note(&format!("Modal · {managed_id}"));
    } else {
        chooser(
            &form,
            owner,
            item,
            "kind",
            "Provider",
            PROFILES.iter().map(|p| (p.name, p.id)),
            p.id,
        );
    }
    if !managed {
        form = form.field("input.name", "Name", "text", text(item, "name"));
    }
    if p.login.is_some() {
        let group = append(&form.controls, "fieldset", "");
        append(&group, "legend", tr("Zugang", "Access"));
        for method in p.methods() {
            let name = match method {
                "device" => tr("ChatGPT-Konto", "ChatGPT account"),
                "browser" => tr("OpenRouter-Konto", "OpenRouter account"),
                "oauth" => tr("Google-API-Konto", "Google API account"),
                _ => tr("API-Schlüssel", "API key"),
            };
            let radio: HtmlInputElement =
                append(&append(&group, "label", name), "input", "").unchecked_into();
            radio.set_type("radio");
            radio.set_name("authMode");
            radio.set_value(method);
            radio.set_checked(method == auth);
            radio.set_onchange(Some(change(owner, item, "authMode").unchecked_ref()));
        }
    }
    if !hosted(p.id) {
        form = form.note(models::trust(p.id).0)
    }
    let mut outer = None;
    if modal {
        if !locked {
            chooser(
                &form,
                owner,
                item,
                "modalMode",
                tr("Modal-Zugang", "Modal access"),
                [
                    (
                        tr(
                            "Humanizer automatisch bereitstellen",
                            "Deploy Humanizer automatically",
                        ),
                        "managed",
                    ),
                    (
                        tr("Proxy-Token (Web Function)", "Proxy token (Web Function)"),
                        "proxy",
                    ),
                    (
                        tr("API-Token (Modal-Funktion)", "API token (Modal function)"),
                        "native",
                    ),
                ],
                mode,
            );
        }
        form = modal_form(form, item, mode);
    } else if auth == "oauth" {
        form=form.note(tr("Eine eigene Google-Cloud-OAuth-Webanwendung, die Gemini API und ein berechtigtes API-Projekt sind erforderlich. Es gelten API-Kontingente und verbrauchsabhängige Kosten, nicht dein AI-Pro-/Ultra-Abo.","Use a Google Cloud OAuth web app and a project with the Gemini API enabled. API quotas and usage charges apply independently of your AI Pro or Ultra plan."))
        .readonly(tr("OAuth-Callback-Adresse","OAuth callback URL"),&login::callback())
        .field("input.oauthClientId","Google OAuth Client-ID","text",text(item,"oauthClientId"))
        .field("input.oauthProjectId",tr("Google-Cloud-Projekt-ID","Google Cloud project ID"),"text",text(item,"oauthProjectId"))
        .field("input.oauthClientSecret",tr("Google OAuth Client-Secret","Google OAuth client secret"),if existing{"password?"}else{"password"},"");
    } else if auth == "api" {
        let fixed = p.transport != Transport::Direct;
        let note = guidance(p.id);
        if !note.is_empty() {
            form = form.note(note)
        }
        form = form.field(
            "input.credential",
            tr("API-Schlüssel", "API key"),
            if fixed && item["connected"] != true {
                "password"
            } else {
                "password?"
            },
            "",
        );
        if !fixed && !hosted(p.id) {
            let required = p.id == "litellm";
            if !required {
                let group = advanced_group(&form);
                outer = Some(std::mem::replace(&mut form.controls, group));
            }
            form = form.field(
                "input.baseUrl",
                tr("API-Basis-URL", "API base URL"),
                if required { "url" } else { "blank" },
                address,
            );
        }
    } else {
        form=form.note(tr("Nach dem Speichern startet die Anmeldung. Die verfügbaren Modelle werden automatisch geladen.","Sign-in starts after saving. Available models load automatically."));
    }
    if !managed && auth != "oauth" {
        let billing = if item["billingMode"].is_string() {
            item["billingMode"].clone()
        } else if auth == "device" {
            json!("fixed")
        } else {
            json!("metered")
        };
        form=form.select("input.billingMode",tr("Kostenmodell","Billing"),pick(&[
            (tr("Nach Verbrauch","Pay as you go"),"metered"),(tr("Festpreis / Abo","Fixed price / subscription"),"fixed")
        ]),&billing).note(tr("Diese Auswahl betrifft die Kostenanzeige. Über die Abrechnung entscheidet dein Konto beim Anbieter.","This setting affects cost estimates. Your provider determines actual charges."));
    }
    if let Some(controls) = outer {
        form.controls = controls;
        expand(!address.is_empty())
    }
    if existing && !managed && matches!(auth, "api" | "oauth") {
        form = form.note(tr(
            "Lass das geheime Feld leer, um den vorhandenen Zugang für dasselbe Ziel zu behalten.",
            "Leave the secret blank to keep the existing credentials for the same destination.",
        ));
    }
    if p.id == "openai" {
        form = form.select(
            "input.responsesTransport",
            tr("Antwortübertragung", "Response transport"),
            pick(&[
                (tr("Automatisch", "Automatic"), "auto"),
                ("HTTP / SSE", "http"),
                ("WebSocket", "websocket"),
            ]),
            &item["responsesTransport"],
        );
    }
    let signin = auth != "api" && item["connected"] != true;
    let previous = address.trim_end_matches('/').to_owned();
    let connected = item["connected"] == true;
    let native = mode == "native";
    form.execute(
        move |mut args, _| {
            let previous = previous.clone();
            async move {
                if modal {
                    let missing_id = text(&args, "tokenId").trim().is_empty();
                    if missing_id != text(&args, "tokenSecret").trim().is_empty() {
                        return Err(invalid(
                            if missing_id { "tokenId" } else { "tokenSecret" },
                            tr(
                                "Gib beide Teile des Token-Paars ein.",
                                "Enter both parts of the token pair.",
                            ),
                        ));
                    }
                }
                if modal && !managed {
                    let target = if native {
                        format!(
                            "modal://{}/{}/{}",
                            text(&args, "environment").trim(),
                            text(&args, "app").trim(),
                            text(&args, "function").trim()
                        )
                    } else {
                        text(&args["input"], "baseUrl")
                            .trim()
                            .trim_end_matches('/')
                            .to_owned()
                    };
                    let id = text(&args, "tokenId").trim();
                    let secret = text(&args, "tokenSecret").trim();
                    if !id.is_empty() {
                        args["input"]["credential"] = json!(format!("{id}.{secret}"))
                    } else if !connected || previous != target {
                        return Err(invalid(
                            "tokenId",
                            tr(
                                "Gib beide Token für das neue Ziel ein.",
                                "Enter both tokens for the new destination.",
                            ),
                        ));
                    }
                    args["input"]["baseUrl"] = json!(target);
                    args = json!({"input":args["input"]});
                }
                match post(if managed { SETUP } else { SAVE }, args).await {
                    Ok(data) => Ok(Submitted::Finish(data)),
                    Err(error) if error.contains("provider URL") => {
                        if error == "remote provider URL requires HTTPS" {
                            return Err(invalid(
                                "input.baseUrl",
                                tr(
                                    "Für entfernte Provider eine HTTPS-Adresse verwenden.",
                                    "Use HTTPS for a remote provider.",
                                ),
                            ));
                        }
                        Err(invalid("input.baseUrl", &error))
                    }
                    Err(error) => Err(error),
                }
            }
        },
        move |data| {
            let provider = &data[if managed {
                "setupModalHumanizer"
            } else {
                "saveProvider"
            }];
            if let Some(id) = provider["id"].as_str() {
                forms::panel().set_attribute("data-saved-id", id).unwrap();
                if !managed
                    && (signin
                        || provider["connected"] != true
                            && provider["authMode"].as_str().is_some_and(|s| s != "api"))
                {
                    sign_in(json!(id))
                }
            }
        },
    )
}

fn modal_form(mut form: Form, item: &Value, mode: &str) -> Form {
    let model = text(item, "modalModelId");
    let stored = if mode == "managed" {
        !model.is_empty() && item["catalogStatus"] != "disconnected"
    } else {
        item["connected"] == true
    };
    match mode {
        "managed" => {
            let choices = if model.is_empty() {
                pick(&models::HUMANIZER_MODELS)
            } else {
                vec![(model.to_string(), json!(model))]
            };
            form=form.note(tr("Zentrale stellt den Humanizer mit deinem API-Token in deinem Modal-Workspace bereit. Das kann einige Minuten dauern und Kosten verursachen.","Zentrale deploys the Humanizer in your Modal workspace using your API token. This can take several minutes and incur charges."))
                .select("modelId",tr("Humanizer-Modell","Humanizer model"),choices,&item["modalModelId"]);
        }
        "native" => {
            form=form.note(tr("Erstelle das Token-Paar unter API Tokens in den Modal-Einstellungen. Es wird eine bereitgestellte Funktion aufgerufen.","Create an API token pair in Modal settings to call a deployed function."));
            let mut segments = text(item, "baseUrl")
                .strip_prefix("modal://")
                .unwrap_or("main")
                .split('/');
            for (field, title) in [
                ("environment", tr("Modal-Umgebung", "Modal environment")),
                ("app", tr("App-Name", "App name")),
                ("function", tr("Funktionsname", "Function name")),
            ] {
                form = form.field(field, title, "text", segments.next().unwrap_or(""));
                form.control::<HtmlInputElement>(field)
                    .set_pattern(r"[a-zA-Z0-9][a-zA-Z0-9_.\-]{0,99}");
            }
        }
        _ => {
            form = form
                .note(tr(
                    "Verwende ein Paar aus Proxy Tokens für eine Modal Web Function.",
                    "Use a pair of proxy tokens for a Modal Web Function.",
                ))
                .field(
                    "input.baseUrl",
                    tr("Web-Function-URL", "Web Function URL"),
                    "url",
                    text(item, "baseUrl"),
                );
        }
    }
    let proxy = mode == "proxy";
    for (field, title, prefix) in [
        (
            "tokenId",
            tr("Token-ID", "Token ID"),
            if proxy { "wk-" } else { "ak-" },
        ),
        (
            "tokenSecret",
            tr("Token-Secret", "Token secret"),
            if proxy { "ws-" } else { "as-" },
        ),
    ] {
        form = form.field(
            field,
            title,
            if stored { "password?" } else { "password" },
            "",
        );
        let input: HtmlInputElement = form.control(field);
        input.set_pattern(&format!(r"{prefix}[a-zA-Z0-9_\-]+"));
        input.set_placeholder(&format!("{prefix}…"));
    }
    if stored {
        form = form.note(tr(
            "Für dasselbe Ziel kannst du beide Token-Felder leer lassen.",
            "Leave both token fields blank to keep credentials for the same destination.",
        ));
    }
    form
}

fn advanced_group(form: &Form) -> web_sys::Element {
    let label = tr("Erweiterte Einstellungen", "Advanced settings");
    let button = Form::button(&form.controls, label, || {
        expand(
            element("advanced")
                .get_attribute("aria-expanded")
                .as_deref()
                != Some("true"),
        )
    });
    button.set_id("advanced");
    button.set_attribute("aria-label", label).unwrap();
    button
        .set_attribute("aria-controls", "provider-options")
        .unwrap();
    let group = append(&form.controls, "div", "");
    group.set_id("provider-options");
    group
}
fn expand(open: bool) {
    let button = element("advanced");
    button
        .set_attribute("aria-expanded", if open { "true" } else { "false" })
        .unwrap();
    element("provider-options")
        .unchecked_into::<HtmlElement>()
        .set_hidden(!open);
}

fn invalid(name: &str, reason: &str) -> String {
    let controls = element("controls");
    if let Ok(Some(button)) = controls.query_selector("#advanced")
        && button.get_attribute("aria-expanded").as_deref() == Some("false")
    {
        expand(true)
    }
    if let Ok(Some(field)) = controls.query_selector(&format!("[name='{name}']")) {
        field.set_attribute("aria-invalid", "true").unwrap();
    }
    reason.into()
}
