use super::*;
use crate::browser::{post, window};
use forms::{load, rows, text};
use settings::pick;
use wasm_bindgen_futures::spawn_local;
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
                create(owner.clone());
                return;
            }
            let mut options = pick(&[("Bearbeiten", "edit")]);
            if item["authMode"] != "api" {
                options.push(("Anmelden".into(), json!("login")))
            }
            if item["catalogStatus"] != "external" {
                options.push(("Modelle aktualisieren".into(), json!("refresh")))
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
                    _ if !text(&item, "modalModelId").is_empty() => {
                        humanizer(personal, &item["modalModelId"])
                    }
                    _ => edit(&account, &item),
                }
            });
        })
    })
}

fn create(owner: String) {
    let mut options = Vec::new();
    for p in PROFILES {
        for method in p.methods() {
            let auth = match method {
                "device" => "ChatGPT-Konto",
                "browser" => "OpenRouter-Konto",
                "oauth" => "Google-API-Konto",
                _ => "API-Schlüssel",
            };
            options.push((
                format!("{} · {auth}", p.name),
                json!({"kind":p.id,"name":p.name,"authMode":method}),
            ));
        }
    }
    options.push(("Modal · Humanizer einrichten".to_owned(), Value::Null));
    Form::new("Anbieter hinzufügen", "Weiter", "", json!({})).choose(
        "Anbieter und Anmeldung",
        options,
        move |v| {
            if v.is_null() {
                humanizer(!owner.is_empty(), &Value::Null)
            } else {
                edit(&owner, &v)
            }
        },
    )
}

fn humanizer(personal: bool, current: &Value) {
    const SETUP:&str="mutation($tokenId:String,$tokenSecret:String,$modelId:String,$personal:Boolean){
       setupModalHumanizer(tokenId:$tokenId,tokenSecret:$tokenSecret,modelId:$modelId,personal:$personal){id}}";
    Form::new("Modal Humanizer","Einrichten",SETUP,json!({"personal":personal}))
    .select("modelId","Modell",pick(&[("Jialin","jialinyyzz/humanizer"),("Smaug","abacusai/Smaug-Humanizer")]),current)
    .field("tokenId","Modal Token-ID","password?","")
    .field("tokenSecret","Modal Token-Secret","password?","")
    .note("Das Einrichten startet ein Deployment bei Modal. Bei Nutzung können Kosten entstehen. Gespeicherte Zugangsdaten lassen sich mit leeren Feldern weiterverwenden.").save();
}

// Build a fresh input from an allowlist. Stored API keys and OAuth credentials
// never cross the read API. The server verifies scope and endpoint changes.
fn edit(owner: &str, item: &Value) {
    let Some(p) = profile(text(item, "kind")) else {
        actions::inspect("Anbieter", "Unbekannter Anbieter.");
        return;
    };
    let auth = text(item, "authMode");
    let existing = item["id"].is_string();
    let mut input = json!({"ownerId":owner,"kind":p.id,"authMode":auth});
    if existing {
        input["id"] = item["id"].clone();
    }
    let mut form = Form::new(
        "Anbieter einrichten",
        "Speichern",
        SAVE,
        json!({"input":input}),
    )
    .field("input.name", "Name", "text", text(item, "name"));
    if auth == "api" {
        if p.transport == Transport::Direct {
            let url = text(item, "baseUrl");
            form = form.field(
                "input.baseUrl",
                "API-Adresse",
                "blank",
                if url.is_empty() { p.endpoint } else { url },
            );
        }
        if !matches!(p.id, "modal" | "fal" | "replicate") {
            form = form.note(models::trust(p.id).0);
        }
        let label = if p.id == "modal" {
            "Token-ID und Secret (ID.Secret)"
        } else {
            "API-Schlüssel"
        };
        form = form.field("input.credential", label, "password?", "");
    } else if auth == "oauth" {
        form = form
            .field(
                "input.oauthClientId",
                "OAuth-Client-ID",
                "text",
                text(item, "oauthClientId"),
            )
            .field(
                "input.oauthClientSecret",
                "OAuth-Client-Secret",
                "password?",
                "",
            )
            .field(
                "input.oauthProjectId",
                "Google-Projekt-ID",
                "text",
                text(item, "oauthProjectId"),
            );
    }
    if existing && matches!(auth, "api" | "oauth") {
        form=form.note("Für dieselbe Verbindung kannst du das geheime Feld leer lassen. Bei einer neuen Adresse musst du den Schlüssel erneut eingeben.");
    }
    if auth != "oauth" {
        let billing = if !existing && auth == "device" {
            json!("fixed")
        } else {
            item["billingMode"].clone()
        };
        form = form.select(
            "input.billingMode",
            "Abrechnung",
            pick(&[("Nach Verbrauch", "metered"), ("Pauschal", "fixed")]),
            &billing,
        );
    }
    if p.transport == Transport::Direct && !matches!(p.id, "modal" | "fal" | "replicate") {
        form = form.select(
            "input.responsesTransport",
            "Transport",
            pick(&[
                ("Automatisch", "auto"),
                ("HTTP", "http"),
                ("WebSocket", "websocket"),
            ]),
            &item["responsesTransport"],
        );
    }
    form.show(|data| {
        let provider = &data["saveProvider"];
        if provider["authMode"] != "api" && provider["connected"] != true {
            sign_in(provider["id"].clone())
        }
    });
}

fn sign_in(id: Value) {
    let Ok(origin) = window().location().origin() else {
        return;
    };
    load(
        "mutation($id:String!,$redirect:String){login:beginProviderLogin(providerId:$id,redirectUri:$redirect){id method status verificationUrl userCode error}}",
        json!({"id":id,"redirect":format!("{origin}/oauth/callback")}),
        login_result,
    );
}

pub(super) fn login_result(data: Value) {
    let login = &data["login"];
    match text(login, "status") {
        "connected" => {
            actions::inspect("Anbieter", "Anmeldung erfolgreich.");
            return;
        }
        "pending" => (),
        _ => {
            let msg = text(login, "error");
            actions::inspect(
                "Anmeldung",
                if msg.is_empty() {
                    "Die Anmeldung ist abgelaufen oder wurde abgebrochen."
                } else {
                    msg
                },
            );
            return;
        }
    }
    let git = login["connectionId"].is_string();
    let browser = !git && login["method"] == "browser";
    let query = if git {
        "query($account:String!,$id:String!){login:gitLogin(connectionId:$account,loginId:$id){id connectionId method status verificationUrl userCode error}}"
    } else if browser {
        "mutation($id:String!,$code:String!){login:pollProviderLogin(id:$id,code:$code){id method status verificationUrl userCode error}}"
    } else {
        "query($id:String!){login:providerLogin(id:$id){id method status verificationUrl userCode error}}"
    };
    let mut args = json!({"id":login["id"]});
    let cancel = if git {
        args["account"] = login["connectionId"].clone();
        "mutation($account:String!,$id:String!){cancelGitLogin(connectionId:$account,loginId:$id)}"
    } else {
        "mutation($id:String!){cancelProviderLogin(id:$id)}"
    };
    let mut form = Form::new(
        "Beim Anbieter anmelden",
        if browser {
            "Anmelden"
        } else {
            "Status prüfen"
        },
        query,
        args.clone(),
    )
    .link("Anmeldeseite öffnen ↗", text(login, "verificationUrl"));
    if browser {
        form = form.field("code", "Anmeldecode", "password", "")
    }
    if !text(login, "userCode").is_empty() {
        form = form.note(&format!(
            "Code für die Anmeldung · {}",
            text(login, "userCode")
        ))
    }
    if !text(login, "error").is_empty() {
        form = form.note(text(login, "error"))
    }
    form.on_dismiss(move || {
        let vars = args.clone();
        spawn_local(async move {
            let _ = post(cancel, vars).await;
        });
    })
    .show(login_result);
}
