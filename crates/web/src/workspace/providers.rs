use super::login::provider as sign_in;
use super::*;
use forms::{load, rows, text};
use settings::pick;
use zentrale_engine::provider::hosted;
use zentrale_engine::provider::{PROFILES, Transport, profile};

const PROVIDERS: &str = "providers";
const SAVE: &str = "saveProvider";

pub(super) fn list(owner: String) {
    if owner.is_empty() {
        return server();
    }
    load(
        PROVIDERS,
        json!({"personal":!owner.is_empty()}),
        move |data| {
            let title = if owner.is_empty() {
                tr("Globale Anbieter")
            } else {
                tr("Meine Anbieter")
            };
            let root = Form::new(title, tr("Schließen"), "", json!({})).preview("div");
            let account = owner.clone();
            menu::button(&root, tr("Provider hinzufügen"), move || {
                edit(&account, &json!({"kind":"openai","authMode":"api"}))
            });
            for provider in rows(&data, "providers") {
                let (item, account) = (provider.clone(), owner.clone());
                card(
                    &append(&root, "article", ""),
                    provider,
                    false,
                    move |action| {
                        forms::close();
                        open(&account, &item, action)
                    },
                );
            }
        },
    )
}

pub(super) fn open(owner: &str, item: &Value, action: &str) {
    let id = item["id"].clone();
    let args = json!({"id":id});
    let name = text(item, "name");
    match action {
        "login" => sign_in(id),
        "policy" => policy(id),
        "models" if item["connected"] == true => models::browse(item),
        "disconnect" => Form::new(
            tr("Verbindung trennen?"),
            tr("Trennen"),
            "disconnectProvider",
            args,
        )
        .note(name)
        .save(),
        "refresh" => Form::new(
            tr("Modelle aktualisieren"),
            tr("Aktualisieren"),
            "refreshModels",
            args,
        )
        .note(name)
        .save(),
        "delete" => Form::new(
            tr("Verbindung löschen?"),
            tr("Löschen"),
            "deleteProvider",
            args,
        )
        .note(name)
        .save(),
        _ => edit(owner, item),
    }
}

fn card(
    root: &web_sys::Element,
    item: &Value,
    compact: bool,
    action: impl Fn(&'static str) + 'static,
) {
    root.set_text_content(None);
    root.set_attribute("data-provider-account", "").unwrap();
    let kind = text(item, "kind");
    let name = text(item, "name");
    let connected = item["connected"] == true;
    let deploying = item["catalogStatus"] == "deploying";
    let login = item["authMode"] != "api";
    let head = append(root, "header", "");
    let title = append(&head, "div", "");
    append(&title, "h2", name);
    let account = text(item, "accountLabel");
    let label = profile(kind).map_or(kind, |p| p.name);
    append(
        &title,
        "small",
        &[label, account]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
    );
    let mut choices = vec![];
    if !deploying {
        choices.push((tr("Bearbeiten"), "edit"));
    }
    if !hosted(kind) {
        if connected && item["catalogStatus"] != "loading" {
            choices.push((tr("Modelle aktualisieren"), "refresh"));
        }
        choices.push((tr("Modellfreigabe"), "policy"));
    }
    if login && connected {
        choices.push((tr("Erneut anmelden"), "login"));
    }
    if connected || deploying {
        choices.push((tr("Trennen"), "disconnect"));
    }
    choices.push((tr("Entfernen"), "delete"));
    let action = Rc::new(action);
    let select = action.clone();
    menu::actions(
        &head,
        name,
        &choices.iter().map(|(label, _)| *label).collect::<Vec<_>>(),
        move |i| select(choices[i].1),
    );
    let state = append(root, "div", "");
    let caption = if deploying {
        tr("Wird bereitgestellt")
    } else if connected {
        tr("Verbunden")
    } else {
        tr("Nicht verbunden")
    };
    let status = append(&state, "span", caption);
    if connected {
        status.set_class_name("connected")
    }
    let summary = if hosted(kind) {
        tr("GPU-Inferenz").into()
    } else {
        tr("{count} Sprachmodelle").replace("{count}", &item["modelCount"].to_string())
    };
    append(&state, "small", &summary);
    if !compact && !text(item, "catalogError").is_empty() {
        append(root, "small", text(item, "catalogError"));
    }
    let (label, op) = if !connected && login {
        (tr("Anmelden"), "login")
    } else if compact {
        return;
    } else if hosted(kind) {
        (tr("Zugang ansehen"), "show")
    } else {
        (tr("Modelle ansehen"), "models")
    };
    menu::button(root, label, move || action(op));
}

use crate::browser::post;
use forms::{Submitted, append, element};
use web_sys::{HtmlElement, HtmlInputElement, HtmlSelectElement};
const SETUP: &str = "setupModalHumanizer";

pub(super) fn policy(id: Value) {
    const QUERY: &str = "modelPolicy";
    const SAVE: &str = "saveModelPolicy";
    load(QUERY, json!({"id":id}), move |data| {
        let policy = &data["modelPolicy"];
        let ids = rows(policy, "models")
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        Form::new(
            tr("Modellfreigabe"),
            tr("Speichern"),
            SAVE,
            json!({"id":id}),
        )
        .check(
            "input.restricted",
            tr("Nur freigegebene Modelle verwenden"),
            policy["restricted"] == true,
        )
        .multiline(
            "input.models",
            tr("Modell-IDs aus dem Katalog, eine pro Zeile"),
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
        ),
        "lebrel" => tr(
            "Direkt zum attestierten Lebrel-Modell verschlüsselt. Der Schlüssel nutzt auch das Uncensored-Kontingent deines Abos. Mehrverbrauch kann Guthaben kosten.",
        ),
        "nearai" => tr(
            "Verschlüsselt bis zum attestierten NEAR-Modell. Varianten mit „Abliterated“ findest du auch unter „Uncensored“.",
        ),
        "privatemode" => tr(
            "Das Privatemode-SDK prüft die Attestierung und verwendet einen hybriden Post-Quantum-Schlüsselaustausch.",
        ),
        "computecheap" => tr(
            "Compute Cheap rechnet nach API-Guthaben ab. Auch bei Uncensored-Modellen erhält der Anbieter die Inhalte über HTTPS ohne zusätzliche Ende-zu-Ende-Verschlüsselung.",
        ),
        "anthropic" => tr(
            "Verwende einen Anthropic-API-Schlüssel. Die Anmeldung mit einem Claude-Abo ist hier nicht möglich.",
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
        tr("Provider konfigurieren"),
        if managed {
            tr("Bereitstellen")
        } else {
            tr("Speichern")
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
        append(
            &group,
            "legend",
            crate::appearance::variant("Zugang", "Access"),
        );
        for method in p.methods() {
            let name = match method {
                "device" => tr("ChatGPT-Konto"),
                "browser" => tr("OpenRouter-Konto"),
                "oauth" => tr("Google-API-Konto"),
                _ => tr("API-Schlüssel"),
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
                tr("Modal-Zugang"),
                [
                    (tr("Humanizer automatisch bereitstellen"), "managed"),
                    (tr("Proxy-Token (Web Function)"), "proxy"),
                    (
                        crate::appearance::variant(
                            "API-Token (Modal-Funktion)",
                            "API token (Modal function)",
                        ),
                        "native",
                    ),
                ],
                mode,
            );
        }
        form = modal_form(form, item, mode);
    } else if auth == "oauth" {
        form=form.note(tr("Eine eigene Google-Cloud-OAuth-Webanwendung, die Gemini API und ein berechtigtes API-Projekt sind erforderlich. Es gelten API-Kontingente und verbrauchsabhängige Kosten, nicht dein AI-Pro-/Ultra-Abo."))
        .readonly(tr("OAuth-Callback-Adresse"),&login::callback())
        .field("input.oauthClientId","Google OAuth Client-ID","text",text(item,"oauthClientId"))
        .field("input.oauthProjectId",tr("Google-Cloud-Projekt-ID"),"text",text(item,"oauthProjectId"))
        .field("input.oauthClientSecret",tr("Google OAuth Client-Secret"),if existing{"password?"}else{"password"},"");
    } else if auth == "api" {
        let fixed = p.transport != Transport::Direct;
        let note = guidance(p.id);
        if !note.is_empty() {
            form = form.note(note)
        }
        form = form.field(
            "input.credential",
            tr("API-Schlüssel"),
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
                tr("API-Basis-URL"),
                if required { "url" } else { "blank" },
                address,
            );
        }
    } else {
        form=form.note(tr("Nach dem Speichern startet die Anmeldung. Die verfügbaren Modelle werden automatisch geladen."));
    }
    if !managed && auth != "oauth" {
        let billing = if item["billingMode"].is_string() {
            item["billingMode"].clone()
        } else if auth == "device" {
            json!("fixed")
        } else {
            json!("metered")
        };
        form=form.select("input.billingMode",tr("Kostenmodell"),pick(&[
            (tr("Nach Verbrauch"),"metered"),(tr("Festpreis / Abo"),"fixed")
        ]),&billing).note(tr("Diese Auswahl betrifft die Kostenanzeige. Über die Abrechnung entscheidet dein Konto beim Anbieter."));
    }
    if let Some(controls) = outer {
        form.controls = controls;
        expand(!address.is_empty())
    }
    if existing && !managed && matches!(auth, "api" | "oauth") {
        form = form.note(tr(
            "Lass das geheime Feld leer, um den vorhandenen Zugang für dasselbe Ziel zu behalten.",
        ));
    }
    if p.id == "openai" {
        form = form.select(
            "input.responsesTransport",
            tr("Antwortübertragung"),
            pick(&[
                (tr("Automatisch"), "auto"),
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
                            tr("Gib beide Teile des Token-Paars ein."),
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
                            tr("Gib beide Token für das neue Ziel ein."),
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
                                tr("Für entfernte Provider eine HTTPS-Adresse verwenden."),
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
            form=form.note(tr("Zentrale stellt den Humanizer mit deinem API-Token in deinem Modal-Workspace bereit. Das kann einige Minuten dauern und Kosten verursachen."))
                .select("modelId",tr("Humanizer-Modell"),choices,&item["modalModelId"]);
        }
        "native" => {
            form=form.note(tr("Erstelle das Token-Paar unter API Tokens in den Modal-Einstellungen. Es wird eine bereitgestellte Funktion aufgerufen."));
            let mut segments = text(item, "baseUrl")
                .strip_prefix("modal://")
                .unwrap_or("main")
                .split('/');
            for (field, title) in [
                ("environment", tr("Modal-Umgebung")),
                ("app", tr("App-Name")),
                ("function", tr("Funktionsname")),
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
                ))
                .field(
                    "input.baseUrl",
                    tr("Web-Function-URL"),
                    "url",
                    text(item, "baseUrl"),
                );
        }
    }
    let proxy = mode == "proxy";
    for (field, title, prefix) in [
        ("tokenId", tr("Token-ID"), if proxy { "wk-" } else { "ak-" }),
        (
            "tokenSecret",
            tr("Token-Secret"),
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
        ));
    }
    form
}

fn advanced_group(form: &Form) -> web_sys::Element {
    let label = tr("Erweiterte Einstellungen");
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

pub(super) fn server() {
    load("modelServer", json!({}), |data| {
        let config = &data["modelServer"];
        let title = tr("Modellserver");
        if config["locked"] == true {
            return Form::new(title, tr("Schließen"), "", json!({}))
                .note(text(config, "name"))
                .note(text(config, "model"))
                .note(tr("Die Serverumgebung verwaltet diese Verbindung."))
                .secondary(tr("Modellfreigaben"), || models::releases::open(false))
                .save();
        }
        let destination = config["destination"].clone();
        let mut form = Form::new(
            title,
            tr("Speichern"),
            "saveModelServer",
            json!({"destination":destination}),
        )
        .field(
            "url",
            tr("Chat-Completions-Adresse"),
            "url",
            text(config, "url"),
        )
        .field("model", tr("Standardmodell"), "text", text(config, "model"))
        .field("key", tr("API-Schlüssel"), "password?", "");
        let url: web_sys::HtmlInputElement = form.control("url");
        url.set_placeholder("https://…/v1/chat/completions");
        form.control::<web_sys::HtmlInputElement>("key")
            .set_autocomplete("off");
        if config["hasKey"] == true {
            form = form
                .note(tr(
                    "Leer lassen, um den bisherigen Schlüssel für dieselbe Adresse zu behalten.",
                ))
                .check("removeKey", tr("Gespeicherten Schlüssel entfernen"), false);
        }
        form=form.list("models",tr("Weitere Modell-IDs (kommagetrennt)"),&config["models"])
            .note(tr("Der Anbieter erhält Nachrichten und Anhänge. Diese Verbindung hat keinen verifizierten TEE-Schutz."));
        if !text(config, "url").is_empty() {
            form = form.secondary(tr("Verbindung trennen"), move || {
                Form::new(
                    tr("Verbindung trennen?"),
                    tr("Trennen"),
                    "saveModelServer",
                    json!({"destination":destination,"disconnect":true}),
                )
                .note(tr(
                    "Der Zugang wird gelöscht. Bestehende Unterhaltungen bleiben erhalten.",
                ))
                .save()
            });
        }
        form.show(|_| models::releases::open(false));
    })
}
