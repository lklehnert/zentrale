//! Browser authorization for providers that issue an inference API key.
use super::*;
use axum::{extract::Query, response::Html};
use openidconnect::{PkceCodeChallenge, url::Url};
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroize;

pub const CALLBACK: &str = "/auth/provider/callback";
pub const RETURN: &str = "/auth/provider/return";
const COOKIE: &str = "zentrale_provider_flow";
const EXPIRED: &str = "Diese Anbieter-Anmeldung ist abgelaufen. Starte sie erneut.";
const FAILED: &str = "Der Anbieter konnte die Anmeldung nicht abschließen.";
const TTL: i64 = 600;

#[derive(Default)]
pub struct Logins(Mutex<HashMap<String, Flow>>);

struct Flow {
    session: String,
    browser: String,
    args: Value,
    callback: String,
    verifier: Zeroizing<String>,
    expires: i64,
    code: Option<Zeroizing<String>>,
}

fn owner<'a>(user: &'a Value, args: &Value) -> Result<Option<&'a str>> {
    if args["personal"] == true {
        Ok(Some(text(user, "id")))
    } else {
        chat::admin(user)?;
        Ok(None)
    }
}

pub fn begin(app: &App, headers: &HeaderMap, args: &Value) -> Result<Response> {
    let kind = text(args, "preset");
    let authorize = match kind {
        "openrouter" => "https://openrouter.ai/auth",
        "tinfoil" => "https://dash.tinfoil.sh/oauth/authorize",
        _ => return Err("Für diesen Anbieter ist keine Browser-Anmeldung verfügbar.".into()),
    };
    let user = app.require(&app.store()?.db, headers)?;
    let owner = owner(&user, args)?;
    let config = app.turns.config.display(owner);
    if config["locked"] == true {
        return Err("Die Serverumgebung verwaltet diese Verbindung.".into());
    }
    let mut providers =
        std::iter::once(&config).chain(config["additional"].as_array().into_iter().flatten());
    if let Some(item) = providers.find(|item| item["official"] == true && item["kind"] == kind)
        && (args["create"] == true || args["providerId"] != item["providerId"])
    {
        return Err("Dieser Anbieter ist bereits verbunden. Öffne seine Einstellungen, um dich erneut anzumelden.".into());
    }
    let origin = headers
        .get(h::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .ok_or(Error::Session)?;
    let callback = format!("{origin}{CALLBACK}");
    let state = id()?;
    let browser = id()?;
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let mut url = Url::parse(authorize).map_err(|_| Error::Internal)?;
    url.query_pairs_mut()
        .append_pair(
            if kind == "openrouter" {
                "callback_url"
            } else {
                "redirect_uri"
            },
            &callback,
        )
        .append_pair("state", &state)
        .append_pair("code_challenge", challenge.as_str())
        .append_pair("code_challenge_method", "S256");
    if kind == "openrouter" {
        url.query_pairs_mut().append_pair("key_label", "Zentrale");
    }
    let session = accounts::digest(&accounts::cookie(headers));
    let mut pending = app.provider_logins.0.lock().map_err(|_| Error::Internal)?;
    pending.retain(|_, entry| entry.expires > now() && entry.session != session);
    if pending.len() >= 256 {
        return Err(
            "Zu viele Anbieter-Anmeldungen gleichzeitig. Versuche es später erneut.".into(),
        );
    }
    pending.insert(
        state.clone(),
        Flow {
            session,
            browser: accounts::digest(&browser),
            args: json!({"create":args["create"],"providerId":args["providerId"],
                "destination":args["destination"],"personal":args["personal"],"preset":kind}),
            callback,
            expires: now() + TTL,
            verifier: Zeroizing::new(verifier.secret().clone()),
            code: None,
        },
    );
    let secure = if app.origins.secure { "; Secure" } else { "" };
    let headers = [
        (
            h::SET_COOKIE,
            format!(
                "{COOKIE}={browser}; Max-Age={TTL}; Path={CALLBACK}; HttpOnly; SameSite=Lax{secure}"
            ),
        ),
        (h::CACHE_CONTROL, "no-store".into()),
    ];
    Ok((headers, Json(json!({"beginProviderLogin":{"id":state,"url":url.as_str(),"personal":owner.is_some(),"kind":kind}}))).into_response())
}

#[derive(Deserialize)]
pub struct Callback {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
}

pub async fn callback(
    State(app): State<App>,
    headers: HeaderMap,
    Query(mut query): Query<Callback>,
) -> Response {
    let browser = headers
        .get_all(h::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|value| value.trim().split_once('='))
        .find_map(|(name, value)| (name == COOKIE && config::valid_id(value)).then_some(value));
    if let Some(browser) = browser.map(accounts::digest)
        && let Ok(mut pending) = app.provider_logins.0.lock()
    {
        let entry = match query.state.as_deref() {
            Some(state) if config::valid_id(state) => pending.get_mut(state),
            // OpenRouter can omit state on denial. A browser cookie alone can
            // cancel its own pending flow, but cannot authorize a connection.
            None if query.code.is_none() && query.error.is_some() => {
                pending.values_mut().find(|entry| entry.browser == browser)
            }
            _ => None,
        };
        if let Some(entry) = entry
            && entry.browser == browser
            && entry.expires > now()
            && entry.code.is_none()
        {
            let code = query.code.take().filter(|v| {
                query.error.is_none()
                    && !v.is_empty()
                    && v.len() <= 4096
                    && !v.chars().any(char::is_control)
            });
            entry.code = Some(Zeroizing::new(code.unwrap_or_default()));
        }
    }
    (
        [
            (h::CACHE_CONTROL, "no-store"),
            (h::REFERRER_POLICY, "no-referrer"),
        ],
        Redirect::to(RETURN),
    )
        .into_response()
}

pub async fn returned() -> impl IntoResponse {
    (
        [
            (h::CACHE_CONTROL, "no-store"),
            (
                h::CONTENT_SECURITY_POLICY,
                "default-src 'none'; frame-ancestors 'none'",
            ),
        ],
        Html(
            r#"<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Zentrale</title><p>Wechsle zurück zu Zentrale. Du kannst diesen Tab schließen.</p><p>Return to Zentrale. You can close this tab.</p>"#,
        ),
    )
}

async fn exchange(flow: &Flow, code: &str) -> Result<Zeroizing<String>> {
    let (url, media, body) = if flow.args["preset"] == "openrouter" {
        ("https://openrouter.ai/api/v1/auth/keys", "Content-Type: application/json",
            json!({"code":code,"code_verifier":flow.verifier.as_str(),"code_challenge_method":"S256"}).to_string())
    } else {
        let body = openidconnect::url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "authorization_code")
            .append_pair("code", code)
            .append_pair("redirect_uri", &flow.callback)
            .append_pair("code_verifier", &flow.verifier)
            .finish();
        (
            "https://api.tinfoil.sh/oauth/token",
            "Content-Type: application/x-www-form-urlencoded",
            body,
        )
    };
    let mut value = exchange_request(url, media, &Zeroizing::new(body)).await?;
    let key = if flow.args["preset"] == "openrouter" {
        value["key"].take()
    } else if value["scope"].as_str().unwrap_or_default().is_empty()
        && value["token_type"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("bearer"))
    {
        value["access_token"].take()
    } else {
        return Err(FAILED.into());
    };
    let Value::String(key) = key else {
        return Err(FAILED.into());
    };
    Ok(Zeroizing::new(key))
}

async fn exchange_request(url: &str, media: &str, body: &str) -> Result<Value> {
    let mut child = endpoint::curl(None)
        .map_err(|_| FAILED)?
        .args([
            "--max-time",
            "12",
            "--max-filesize",
            "65536",
            "--header",
            media,
            "--data-binary",
            "@-",
            "--url",
            url,
        ])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|_| FAILED)?;
    child
        .stdin
        .take()
        .ok_or(FAILED)?
        .write_all(body.as_bytes())
        .await
        .map_err(|_| FAILED)?;
    let mut output = Zeroizing::new(Vec::new());
    child
        .stdout
        .take()
        .ok_or(FAILED)?
        .take(65_537)
        .read_to_end(&mut output)
        .await
        .map_err(|_| FAILED)?;
    if output.len() > 65_536 || !child.wait().await.is_ok_and(|s| s.success()) {
        return Err(FAILED.into());
    }
    serde_json::from_slice(&output).map_err(|_| FAILED.into())
}

pub async fn finish(app: &App, headers: &HeaderMap, args: &Value) -> Result<Value> {
    let user = app.require(&app.store()?.db, headers)?;
    let session = accounts::digest(&accounts::cookie(headers));
    let mut flow = {
        let id = text(args, "id");
        let mut pending = app.provider_logins.0.lock().map_err(|_| Error::Internal)?;
        pending.retain(|_, entry| entry.expires > now());
        let flow = pending
            .get(id)
            .filter(|flow| flow.session == session)
            .ok_or(EXPIRED)?;
        owner(&user, &flow.args)?;
        if flow.code.is_none() {
            return Ok(json!({"finishProviderLogin":null}));
        }
        pending.remove(id).ok_or(EXPIRED)?
    };
    let code = flow
        .code
        .take()
        .filter(|c| !c.is_empty())
        .ok_or("Die Anbieter-Anmeldung wurde abgebrochen.")?;
    let key = exchange(&flow, &code).await?;
    let mut store = app.store()?;
    let user = app.require(&store.db, headers)?;
    let owner = owner(&user, &flow.args)?;
    flow.args["key"] = key.to_string().into();
    let result = app.turns.config.update(&mut store, owner, &flow.args);
    if let Value::String(mut key) = flow.args["key"].take() {
        key.zeroize();
    }
    let result = result?;
    app.permissions.send_replace(());
    app.changed.send_replace(());
    Ok(json!({"finishProviderLogin":result}))
}
