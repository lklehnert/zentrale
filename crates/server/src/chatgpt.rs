//! Sign in with ChatGPT credentials are imported by the local pairing script.
use super::*;
use openidconnect::{
    AccessToken, AccessTokenHash, ClientId, IssuerUrl, JwsSigningAlgorithm, Nonce,
    core::{CoreIdToken, CoreIdTokenVerifier, CoreJsonWebKeySet},
    url::form_urlencoded::Serializer,
};
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroize;

pub const PAIR: &str = "/auth/chatgpt/pair";
pub const RESPONSES: &str = "https://api.openai.com/v1/responses";
const ISSUER: &str = "https://auth.openai.com";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const RESOURCE: &str = "https://api.openai.com/v1";
const JWKS: &str = "https://auth.openai.com/.well-known/jwks.json";
const TTL: i64 = 600;
const EXPIRED: &str = "Der Einmalcode ist ungültig oder abgelaufen. Starte die Verbindung erneut.";
const FAILED: &str = "ChatGPT konnte nicht verbunden werden. Prüfe die Abo-Freigabe.";
pub const REAUTH: &str =
    "Die ChatGPT-Anmeldung ist abgelaufen. Verbinde ChatGPT in den Anbietereinstellungen erneut.";
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";

#[derive(Default)]
pub struct Connections {
    pending: Mutex<HashMap<String, Ticket>>,
    refresh: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
struct Ticket {
    user: String,
    receipt: String,
    personal: bool,
    nonce: String,
    until: i64,
    previous: Option<Arc<endpoint::Endpoint>>,
}

impl Ticket {
    fn owner(&self) -> Option<&str> {
        self.personal.then_some(self.user.as_str())
    }

    fn authorize(&self, app: &App, db: &Connection) -> Result<()> {
        if self.until <= now() {
            return Err(EXPIRED.into());
        }
        let user = app
            .account_receipt(db, &self.receipt, &self.user)?
            .ok_or(EXPIRED)?;
        if !self.personal {
            chat::admin(&user)?;
        }
        Ok(())
    }
}

#[derive(Deserialize, serde::Serialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
    expires_in: i64,
    token_type: String,
    scope: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    id_token: String,
}

impl Drop for Tokens {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.id_token.zeroize();
    }
}

impl Tokens {
    fn valid(&self, initial: bool) -> bool {
        self.token_type.eq_ignore_ascii_case("bearer")
            && (1..=86400).contains(&self.expires_in)
            && safe(&self.access_token, 4000)
            && safe(&self.refresh_token, 8192)
            && self.scope.as_ref().map_or(!initial, |scope| {
                scope.split_ascii_whitespace().any(|s| s == PLAN_SCOPE)
            })
            && (!initial || safe(&self.id_token, 16384))
    }
}

#[derive(Deserialize, serde::Serialize)]
struct Session {
    client_id: String,
    subject: String,
    expires: i64,
    tokens: Tokens,
}

#[derive(Deserialize)]
struct Import {
    client_id: String,
    tokens: Tokens,
}

fn safe(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && value.bytes().all(|c| (33..127).contains(&c))
}

fn client_id(id: &str) -> bool {
    id.strip_prefix("oaiapp_").is_some_and(|s| !s.is_empty())
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub fn credential(endpoint: &endpoint::Endpoint) -> String {
    format!("chatgpt/session/{}", endpoint.provider)
}

fn read(store: &mut Store, endpoint: &endpoint::Endpoint) -> Result<Session> {
    let sealed = Zeroizing::new(
        store
            .read(&credential(endpoint))
            .map_err(|_| Error::Internal)?
            .ok_or(REAUTH)?,
    );
    serde_json::from_slice(&sealed).map_err(|_| Error::Internal)
}

pub fn begin(app: &App, headers: &HeaderMap, args: &Value) -> Result<Response> {
    let store = app.store()?;
    let user = app.require(&store.db, headers)?;
    let personal = args["personal"] == true;
    if !personal {
        chat::admin(&user)?;
    }
    let user = text(&user, "id").to_owned();
    let previous = app
        .turns
        .config
        .chatgpt(personal.then_some(user.as_str()))?;
    let code = Zeroizing::new(id()?);
    let mut pending = app.chatgpt.pending.lock().map_err(|_| Error::Internal)?;
    pending
        .retain(|_, t| t.until > now() && (t.personal != personal || personal && t.user != user));
    if pending.len() >= 256 {
        return Err("Zu viele laufende Anmeldungen. Versuche es später erneut.".into());
    }
    pending.insert(
        accounts::digest(&code),
        Ticket {
            user,
            receipt: accounts::digest(&accounts::cookie(headers)),
            personal,
            nonce: id()?,
            until: now() + TTL,
            previous,
        },
    );
    let public =
        json!({"beginChatGptLogin":{"code":code.as_str(),"personal":personal,"expiresIn":TTL}});
    Ok(([(h::CACHE_CONTROL, "no-store")], Json(public)).into_response())
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Pairing {
    Prepare,
    Import { credentials: Import },
}

pub async fn pair(State(app): State<App>, headers: HeaderMap, body: Bytes) -> Response {
    let result: Result<Value> = async {
        let code = headers
            .get(h::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .filter(|v| v.len() == 32 && v.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or(EXPIRED)?;
        if body.len() > 32768
            || headers
                .get(h::CONTENT_TYPE)
                .is_none_or(|v| v != "application/json")
        {
            return Err(FAILED.into());
        }
        let input: Pairing = serde_json::from_slice(&body).map_err(|_| FAILED)?;
        let ticket = {
            let hash = accounts::digest(code);
            let mut pending = app.chatgpt.pending.lock().map_err(|_| Error::Internal)?;
            pending.retain(|_, t| t.until > now());
            match &input {
                Pairing::Prepare => pending.get(&hash).cloned(),
                Pairing::Import { .. } => pending.remove(&hash),
            }
            .ok_or(EXPIRED)?
        };
        let previous = {
            let mut store = app.store()?;
            ticket.authorize(&app, &store.db)?;
            let previous = ticket
                .previous
                .as_ref()
                .map(|e| read(&mut store, e))
                .transpose()?;
            if matches!(input, Pairing::Prepare) {
                return Ok(json!({"nonce":ticket.nonce,"expiresIn":ticket.until-now(),
                    "clientId":previous.as_ref().map(|s| &s.client_id)}));
            }
            previous
        };
        let Pairing::Import {
            credentials: mut import,
        } = input
        else {
            return Err(FAILED.into());
        };
        if !client_id(&import.client_id) || !import.tokens.valid(true) {
            return Err(FAILED.into());
        }
        let jwks = get_json(JWKS, None, 1024 * 1024)
            .await
            .map_err(|_| "Zentrale konnte die OpenAI-Signaturschlüssel nicht laden.")?;
        let subject = identity(&import, &ticket.nonce, jwks)
            .map_err(|_| "Zentrale konnte die ChatGPT-Anmeldung nicht verifizieren.")?;
        if previous
            .as_ref()
            .is_some_and(|s| s.client_id != import.client_id || s.subject != subject)
        {
            return Err(
                "Melde dich beim bisherigen ChatGPT-Konto an oder trenne die alte Verbindung."
                    .into(),
            );
        }
        let catalog = catalog(&import.tokens.access_token).await?;
        import.tokens.id_token.zeroize();
        let session = Session {
            client_id: import.client_id,
            subject,
            expires: now() + import.tokens.expires_in,
            tokens: import.tokens,
        };
        let data = Zeroizing::new(serde_json::to_vec(&session).map_err(|_| Error::Internal)?);
        let mut store = app.store()?;
        ticket.authorize(&app, &store.db)?;
        app.turns.config.connect_chatgpt(
            &mut store,
            ticket.owner(),
            ticket.previous.as_ref(),
            &data,
            &catalog,
        )?;
        app.permissions.send_replace(());
        app.changed.send_replace(());
        Ok(json!({"connected":true,"personal":ticket.personal}))
    }
    .await;
    let response = match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => error.into_response(),
    };
    ([(h::CACHE_CONTROL, "no-store")], response).into_response()
}

fn identity(import: &Import, nonce: &str, jwks: Value) -> Result<String> {
    let keys: CoreJsonWebKeySet = serde_json::from_value(jwks).map_err(|_| FAILED)?;
    let issuer = IssuerUrl::new(ISSUER.into()).map_err(|_| FAILED)?;
    let client = ClientId::new(import.client_id.clone());
    let verifier = CoreIdTokenVerifier::new_public_client(client.clone(), issuer, keys);
    let token: CoreIdToken = import.tokens.id_token.parse().map_err(|_| FAILED)?;
    let alg = token.signing_alg().map_err(|_| FAILED)?;
    if alg.uses_shared_secret() || alg.key_type().is_none() {
        return Err(FAILED.into());
    }
    let claims = token
        .claims(&verifier, &Nonce::new(nonce.into()))
        .map_err(|_| FAILED)?;
    if let Some(expected) = claims.access_token_hash() {
        let key = token.signing_key(&verifier).map_err(|_| FAILED)?;
        let access = AccessToken::new(import.tokens.access_token.clone());
        if &AccessTokenHash::from_token(&access, alg, key).map_err(|_| FAILED)? != expected {
            return Err(FAILED.into());
        }
    }
    let subject = claims.subject().as_str();
    if claims.audiences().len() != 1
        || claims.authorized_party().is_some_and(|v| v != &client)
        || claims.issue_time().timestamp() > now() + 300
        || !safe(subject, 255)
    {
        return Err(FAILED.into());
    }
    Ok(subject.to_owned())
}

async fn get_json(url: &str, access: Option<&str>, limit: u64) -> Result<Value> {
    let bearer = access.map(|v| Zeroizing::new(format!("Bearer {v}")));
    let mut cmd = endpoint::curl(bearer.as_ref().map(|v| ("Authorization", v.as_str())))
        .map_err(|_| FAILED)?;
    cmd.args(["--url", url]);
    request_json(&mut cmd, None, limit).await
}

async fn request_json<T: serde::de::DeserializeOwned>(
    cmd: &mut tokio::process::Command,
    form: Option<&str>,
    limit: u64,
) -> Result<T> {
    // curl 7.88 rejects both failure modes together. The shared command sets --fail.
    cmd.args([
        "--no-fail",
        "--fail-with-body",
        "--max-time",
        "25",
        "--max-filesize",
        &limit.to_string(),
    ]);
    if form.is_some() {
        cmd.args([
            "--header",
            "Content-Type: application/x-www-form-urlencoded",
            "--data-binary",
            "@-",
        ])
        .stdin(Stdio::piped());
    }
    let mut child = cmd.spawn().map_err(|_| FAILED)?;
    if let Some(form) = form {
        child
            .stdin
            .take()
            .ok_or(FAILED)?
            .write_all(form.as_bytes())
            .await
            .map_err(|_| FAILED)?;
    }
    let mut bytes = Zeroizing::new(Vec::new());
    child
        .stdout
        .take()
        .ok_or(FAILED)?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| FAILED)?;
    if bytes.len() as u64 > limit {
        return Err(FAILED.into());
    }
    let status = child.wait().await.map_err(|_| FAILED)?;
    if !status.success() {
        if form.is_some()
            && status.code() == Some(22)
            && serde_json::from_slice::<Value>(&bytes).is_ok_and(|v| v["error"] == "invalid_grant")
        {
            return Err(Error::ActionRequired(REAUTH));
        }
        return Err(FAILED.into());
    }
    serde_json::from_slice(&bytes).map_err(|_| FAILED.into())
}

pub async fn catalog(access: &str) -> Result<Value> {
    const UNAVAILABLE: &str = "Die Modelle für dieses ChatGPT-Konto konnten nicht geladen werden.";
    let raw = get_json(
        "https://api.openai.com/v1/models",
        Some(access),
        8 * 1024 * 1024,
    )
    .await
    .map_err(|_| UNAVAILABLE)?;
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for row in raw["models"].as_array().ok_or(UNAVAILABLE)? {
        let id = text(row, "slug");
        let name = text(row, "display_name");
        if row["visibility"] != "list" || !safe(id, 256) || name.len() > 1024 || !seen.insert(id) {
            continue;
        }
        let levels: Vec<_> = zentrale_engine::effort::inferred("openai", id)
            .split_whitespace()
            .collect();
        rows.push(json!({"id":id,"name":if name.is_empty(){id}else{name},"reasoningLevels":levels,"discovered":true}));
    }
    if rows.is_empty() || rows.len() > 1000 {
        return Err(UNAVAILABLE.into());
    }
    Ok(rows.into())
}

pub async fn access(
    app: &App,
    endpoint: &Arc<endpoint::Endpoint>,
    network: Network,
) -> Result<Zeroizing<String>> {
    let mut session = read_current(app, endpoint)?;
    if session.expires <= now() + 60 {
        // A cancelled chat must not interrupt storage after the server rotates the token.
        session = tokio::spawn(refresh(app.clone(), endpoint.clone(), network))
            .await
            .map_err(|_| Error::Internal)??;
    }
    Ok(Zeroizing::new(std::mem::take(
        &mut session.tokens.access_token,
    )))
}

fn read_current(app: &App, endpoint: &Arc<endpoint::Endpoint>) -> Result<Session> {
    let mut store = app.store()?;
    if !app.turns.config.active(endpoint) {
        return Err(Error::ActionRequired(
            "Die Modellverbindung wurde geändert.",
        ));
    }
    read(&mut store, endpoint)
}

async fn refresh(app: App, endpoint: Arc<endpoint::Endpoint>, network: Network) -> Result<Session> {
    let _slot = app.chatgpt.refresh.lock().await;
    let mut session = read_current(&app, &endpoint)?;
    if session.expires > now() + 60 {
        return Ok(session);
    }
    let mut cmd = endpoint::curl(None).map_err(|_| FAILED)?;
    cmd.args(["--url", TOKEN]);
    let _tunnel = app
        .turns
        .routes
        .bind(network, &mut cmd)
        .await
        .map_err(|_| FAILED)?;
    let form = Zeroizing::new(
        Serializer::new(String::new())
            .append_pair("grant_type", "refresh_token")
            .append_pair("client_id", &session.client_id)
            .append_pair("refresh_token", &session.tokens.refresh_token)
            .append_pair("resource", RESOURCE)
            .finish(),
    );
    let mut tokens: Tokens = request_json(&mut cmd, Some(&form), 65536).await?;
    if !tokens.valid(false) {
        return Err(Error::ActionRequired(REAUTH));
    }
    tokens.id_token.zeroize();
    session.expires = now() + tokens.expires_in;
    session.tokens = tokens;
    let data = Zeroizing::new(serde_json::to_vec(&session).map_err(|_| Error::Internal)?);
    let mut store = app.store()?;
    if !app.turns.config.active(&endpoint) {
        return Err(Error::ActionRequired(
            "Die Modellverbindung wurde geändert.",
        ));
    }
    store
        .with_credential(&credential(&endpoint), Some(&data), |_| Ok(()))
        .map_err(|_| Error::Internal)?;
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, BufReader};

    #[tokio::test]
    async fn curl_reads_success_and_keeps_oauth_error_bodies() {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for (status, body) in [
                ("200 OK", r#"{"keys":[]}"#),
                ("400 Bad Request", r#"{"error":"invalid_grant"}"#),
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = BufReader::new(&mut socket);
                let mut line = String::new();
                loop {
                    line.clear();
                    if request.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                socket
                    .write_all(
                        format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                            .as_bytes(),
                    )
                    .await
                    .unwrap();
            }
        });
        let mut keys = endpoint::curl(None).unwrap();
        keys.arg(&url);
        assert_eq!(
            request_json::<Value>(&mut keys, None, 1024).await.unwrap(),
            json!({"keys":[]})
        );
        let mut refresh = endpoint::curl(None).unwrap();
        refresh.arg(&url);
        assert!(matches!(
            request_json::<Value>(&mut refresh, Some(""), 1024).await,
            Err(Error::ActionRequired(REAUTH))
        ));
        server.await.unwrap();
    }

    #[test]
    fn a_chatgpt_connection_has_one_encrypted_session_and_keeps_its_scope() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.sqlite");
        let mut store = Store::new(database::prepare(&path).unwrap(), &path, false).unwrap();
        let config = endpoint::ConnectionConfig::load(&mut store).unwrap();
        let catalog = json!([{"id":"test-model","name":"Test model","discovered":true}]);
        let secret = b"synthetic-session-test";
        let personal = config
            .connect_chatgpt(&mut store, Some("tester"), None, secret, &catalog)
            .unwrap();
        let global = config
            .connect_chatgpt(&mut store, None, None, b"synthetic-global", &catalog)
            .unwrap();
        assert!(config.provider(&personal.provider, Some("other")).is_err());
        assert!(config.provider(&global.provider, Some("other")).is_ok());
        assert!(personal.request(None).is_err());
        let encrypted: Vec<u8> = store
            .db
            .query_row(
                "SELECT ciphertext FROM credential_records WHERE name=?",
                [credential(&personal)],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!encrypted.windows(secret.len()).any(|part| part == secret));
        assert_eq!(store.read(&credential(&personal)).unwrap().unwrap(), secret);
        assert_eq!(
            models::response_name(&store.db, &personal.provider, "test-model").unwrap(),
            "Test model"
        );

        let reopened = endpoint::ConnectionConfig::load(&mut store).unwrap();
        let saved = reopened.chatgpt(Some("tester")).unwrap().unwrap();
        assert_eq!(saved.provider, personal.provider);
        let updated = reopened
            .connect_chatgpt(
                &mut store,
                Some("tester"),
                Some(&saved),
                b"renewed",
                &catalog,
            )
            .unwrap();
        assert_eq!(updated.provider, personal.provider);
        reopened.update(&mut store, Some("tester"), &json!({
            "providerId": updated.provider, "destination": updated.destination(), "disconnect": true,
        })).unwrap();
        assert!(store.read(&credential(&updated)).unwrap().is_none());
        assert_eq!(
            store.read(&credential(&global)).unwrap().unwrap(),
            b"synthetic-global"
        );
    }
}
