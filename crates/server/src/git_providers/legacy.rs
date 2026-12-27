//! Adopt the old forge session under its original owner's account. Refresh
//! uses that forge's exact HTTPS origin and the chat's selected network.
use super::*;
use openidconnect::url::form_urlencoded::Serializer;
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroize;

const RECONNECT: &str = "Die Git-Anmeldung ist abgelaufen. Verbinde das Konto erneut.";
static REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Deserialize, Serialize)]
pub(super) struct Session {
    pub access: String,
    refresh: String,
    client: String,
    secret: String,
    expires: i64,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.access.zeroize();
        self.refresh.zeroize();
        self.secret.zeroize();
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Prior {
    public: Value,
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    token_expiry: String,
    #[serde(default)]
    secret: String,
}

impl Drop for Prior {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.secret.zeroize();
    }
}

fn token(value: &str) -> bool {
    !value.is_empty() && value.len() <= 2000 && value.bytes().all(|c| c.is_ascii_graphic())
}

pub fn activate(store: &mut Store) -> database::Result<()> {
    let old = store
        .db
        .prepare(
            "SELECT id,parent_id,data FROM integrations
      WHERE kind='git_account' AND id NOT GLOB 'native-git-*' AND data->>'migratedTo' IS NULL",
        )?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Value>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (old_id, owner, snapshot) in old {
        // The Go application reserved the unqualified namespace for this user.
        let owner = if owner.is_empty() {
            "initial-admin"
        } else {
            &owner
        };
        if !store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM users WHERE id=?)",
            [owner],
            |r| r.get::<_, bool>(0),
        )? {
            continue;
        }
        let data = store
            .read(&format!("git_account/{old_id}"))?
            .map(Zeroizing::new);
        let mut prior = if let Some(data) = data {
            serde_json::from_slice::<Prior>(&data).map_err(|_| "invalid imported Git credential")?
        } else if snapshot["storageVersion"].as_u64().unwrap_or_default() == 0 {
            serde_json::from_value::<Prior>(snapshot).map_err(|_| "invalid imported Git account")?
        } else {
            continue;
        };
        let info = &prior.public;
        let kind = text(info, "kind");
        let Ok(base) = origin(kind, text(info, "baseUrl")) else {
            continue;
        };
        if !token(&prior.access_token) || text(info, "userName").is_empty() {
            continue;
        }
        let id = format!("{PREFIX}{}", accounts::digest(&old_id));
        let name = config::display_name(text(info, "name")).unwrap_or(kind);
        let expires = if prior.token_expiry.is_empty() {
            0
        } else {
            store
                .db
                .query_row("SELECT unixepoch(?)", [&prior.token_expiry], |r| {
                    r.get::<_, Option<i64>>(0)
                })?
                .ok_or("invalid imported Git credential expiry")?
                .max(0)
        };
        let client = text(info, "clientId");
        let client = if client.is_empty() && matches!(kind, "github" | "gitlab") {
            env::var(format!("{}_CLIENT_ID", kind.to_uppercase())).unwrap_or_default()
        } else {
            client.to_owned()
        };
        let secret = if prior.secret.is_empty() && matches!(kind, "github" | "gitlab") {
            env::var(format!("{}_CLIENT_SECRET", kind.to_uppercase())).unwrap_or_default()
        } else {
            std::mem::take(&mut prior.secret)
        };
        let session = Session {
            access: std::mem::take(&mut prior.access_token),
            refresh: std::mem::take(&mut prior.refresh_token),
            client,
            secret,
            expires,
        };
        let raw = Zeroizing::new(serde_json::to_vec(&session)?);
        let info = json!({"id":id,"name":name,"kind":kind,"baseUrl":base,"ownerId":owner,
            "userName":info["userName"],"legacyOAuth":true,"importedOrigin":true});
        store.with_credential(&credential(&id), Some(&raw), |tx| {
            tx.execute(
                "INSERT INTO integrations(kind,id,parent_id,data,created_at)
              VALUES('git_account',?,'',?,?)",
                params![
                    id,
                    info,
                    timestamp(tx).map_err(|_| "timestamp unavailable")?
                ],
            )?;
            tx.execute(
                "UPDATE integrations SET data=json_object('migratedTo',?)
              WHERE kind='git_account' AND id=?",
                params![id, old_id],
            )?;
            tx.execute(
                "DELETE FROM credential_records WHERE name=?",
                [format!("git_account/{old_id}")],
            )?;
            Ok(())
        })?;
    }
    Ok(())
}

fn epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn expired(account: &Account) -> bool {
    account
        .oauth
        .as_ref()
        .is_some_and(|s| s.expires != 0 && s.expires <= epoch() + 60)
}

pub(super) async fn authorize(app: &App, account: Account, network: Network) -> Result<Account> {
    if !expired(&account) {
        return Ok(account);
    }
    let _refresh = REFRESH.lock().await;
    let id = text(&account.info, "id");
    let owner = json!({"id":account.info["ownerId"]});
    let latest = Account::load(&mut *app.store()?, &owner, id)?;
    if !expired(&latest) {
        return Ok(latest);
    }
    let session = latest.oauth.as_ref().ok_or(RECONNECT)?;
    let rotated = refresh(app, &latest.info, session, network).await?;
    let mut store = app.store()?;
    let stored = Account::load(&mut store, &owner, id)?;
    if stored.token == latest.token
        && stored
            .oauth
            .as_ref()
            .is_some_and(|s| s.refresh == session.refresh)
    {
        let raw = Zeroizing::new(serde_json::to_vec(&rotated).map_err(|_| Error::Internal)?);
        store
            .with_credential(&credential(id), Some(&raw), |_| Ok(()))
            .map_err(|_| Error::Internal)?;
    }
    Account::load(&mut store, &owner, id)
}

async fn refresh(app: &App, info: &Value, current: &Session, network: Network) -> Result<Session> {
    if !token(&current.refresh) || current.client.is_empty() {
        return Err(RECONNECT.into());
    }
    let path = if info["kind"] == "gitlab" {
        "/oauth/token"
    } else {
        "/login/oauth/access_token"
    };
    let url = format!("{}{path}", text(info, "baseUrl"));
    let payload = {
        let mut form = Serializer::new(String::new());
        form.append_pair("grant_type", "refresh_token")
            .append_pair("refresh_token", &current.refresh)
            .append_pair("client_id", &current.client)
            .append_pair("client_secret", &current.secret);
        Zeroizing::new(form.finish())
    };
    let mut cmd = endpoint::curl(None).map_err(|_| FAILED)?;
    cmd.args([
        "--proto",
        "=https",
        "--max-time",
        "20",
        "--max-filesize",
        "65536",
        "--header",
        "Accept: application/json",
        "--header",
        "Content-Type: application/x-www-form-urlencoded",
        "--data-binary",
        "@-",
        "--url",
        &url,
    ])
    .stdin(Stdio::piped());
    let _route = app
        .turns
        .routes
        .bind(network, &mut cmd)
        .await
        .map_err(|_| FAILED)?;
    let mut child = cmd.spawn().map_err(|_| FAILED)?;
    child
        .stdin
        .take()
        .ok_or(Error::Internal)?
        .write_all(payload.as_bytes())
        .await
        .map_err(|_| FAILED)?;
    let reply = child.wait_with_output().await.map_err(|_| FAILED)?;
    if !reply.status.success() {
        return Err(FAILED.into());
    }
    let bytes = Zeroizing::new(reply.stdout);
    #[derive(Deserialize)]
    struct Rotation {
        access_token: String,
        #[serde(default)]
        refresh_token: String,
        expires_in: u32,
    }
    let mut rotated: Rotation = serde_json::from_slice(&bytes).map_err(|_| RECONNECT)?;
    if !token(&rotated.access_token) || rotated.expires_in == 0 {
        rotated.access_token.zeroize();
        rotated.refresh_token.zeroize();
        return Err(RECONNECT.into());
    }
    Ok(Session {
        access: rotated.access_token,
        refresh: if rotated.refresh_token.is_empty() {
            current.refresh.clone()
        } else {
            rotated.refresh_token
        },
        client: current.client.clone(),
        secret: current.secret.clone(),
        expires: epoch() + i64::from(rotated.expires_in),
    })
}
