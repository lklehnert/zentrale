//! The native GPU rewriter takes a batch and returns it in the same order.
use super::*;
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const NAME: &str = "native_smaug";
pub const PROVIDER: &str = "smaug";
pub const MODEL: &str = "abacusai/Smaug-Humanizer";
const INVALID: &str = "Ungültige Humanizer-Verbindung.";
const FAILED: &str = "Der Smaug-Humanizer konnte den Text nicht bearbeiten.";

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
pub struct Target {
    address: String,
    auth: String,
    revision: String,
}

pub fn target(db: &Connection) -> Result<Option<Target>> {
    let value: Option<Value> = db
        .query_row("SELECT value FROM settings WHERE name=?", [NAME], |r| {
            r.get(0)
        })
        .optional()?;
    value
        .map(|item| serde_json::from_value(item).map_err(|_| Error::Internal))
        .transpose()
}

pub fn display(db: &Connection) -> Result<Value> {
    Ok(target(db)?.map_or_else(
        || json!({"active":false}),
        |target| json!({"active":true,"url":target.address,"auth":target.auth,"hasKey":target.auth!="none"}),
    ))
}

fn token(key: &str) -> bool {
    !key.is_empty() && key.len() <= 1500 && key.bytes().all(|c| c.is_ascii_graphic())
}

pub fn configure(store: &mut Store, input: &Value) -> Result<Value> {
    let address = text(input, "url").trim();
    let choice = if address.is_empty() {
        None
    } else {
        let uri: Uri = address.parse().map_err(|_| INVALID)?;
        if uri.scheme_str() != Some("https")
            || uri
                .authority()
                .is_none_or(|a| a.as_str().contains(['@', '%']))
            || uri.host().is_none_or(|host| !host.contains('.'))
            || uri.query().is_some()
            || address.len() > 2048
            || address.contains(['#', '\\'])
        {
            return Err(INVALID.into());
        }
        let auth = text(input, "auth");
        let (key, secret) = (text(input, "key"), text(input, "secret"));
        let target = Target {
            address: address.into(),
            auth: auth.into(),
            revision: id()?,
        };
        let credentials = match auth {
            "none" if key.is_empty() && secret.is_empty() => None,
            "bearer" if token(key) && secret.is_empty() => Some(Zeroizing::new(key.into())),
            "modal" if token(key) && token(secret) => {
                Some(Zeroizing::new(format!("{key}\n{secret}")))
            }
            "bearer" | "modal"
                if key.is_empty()
                    && secret.is_empty()
                    && self::target(&store.db)?
                        .is_some_and(|t| t.address == address && t.auth == auth) =>
            {
                let bytes = Zeroizing::new(
                    store
                        .read(NAME)
                        .map_err(|_| Error::Internal)?
                        .ok_or(INVALID)?,
                );
                Some(Zeroizing::new(
                    std::str::from_utf8(&bytes).map_err(|_| INVALID)?.to_owned(),
                ))
            }
            _ => return Err(INVALID.into()),
        };
        Some((target, credentials))
    };
    store.with_credential(NAME, choice.as_ref().and_then(|(_,key)|key.as_ref()).map(|key|key.as_bytes()), |db| {
        if let Some((target, _)) = &choice {
            db.execute(
                "INSERT INTO settings (name,value) VALUES (?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
                params![NAME,json!(target)],
            )?;
        } else {
            db.execute("DELETE FROM settings WHERE name=?", [NAME])?;
        }
        Ok(())
    }).map_err(|_| Error::Internal)?;
    display(&store.db)
}

pub async fn call(
    app: &App,
    target: &Target,
    network: Network,
    texts: &[String],
) -> Result<Vec<String>> {
    let mut command = {
        let mut store = app.store()?;
        if self::target(&store.db)?.as_ref() != Some(target) {
            return Err(Error::Session);
        }
        let key = Zeroizing::new(
            store
                .read(NAME)
                .map_err(|_| Error::Internal)?
                .unwrap_or_default(),
        );
        let value = std::str::from_utf8(&key).map_err(|_| INVALID)?;
        match target.auth.as_str() {
            "none" => endpoint::curl(None),
            "bearer" if token(value) => {
                let header = Zeroizing::new(format!("Bearer {value}"));
                endpoint::curl(Some(("Authorization", &header)))
            }
            "modal" => {
                let (key, secret) = value.split_once('\n').ok_or(INVALID)?;
                endpoint::curl_headers(&[("Modal-Key", key), ("Modal-Secret", secret)])
            }
            _ => return Err(INVALID.into()),
        }
        .map_err(|_| FAILED)?
    };
    let _route = app
        .turns
        .routes
        .bind(network, &mut command)
        .await
        .map_err(|_| FAILED)?;
    let mut process = command
        .args([
            "--max-time",
            "240",
            "--max-filesize",
            "2097152",
            "--proto",
            "=https",
            "--header",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
            "--url",
            &target.address,
        ])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|_| FAILED)?;
    let data = Zeroizing::new(json!({"model":MODEL,"texts":texts}).to_string());
    process
        .stdin
        .take()
        .ok_or(FAILED)?
        .write_all(data.as_bytes())
        .await
        .map_err(|_| FAILED)?;
    let mut result = Vec::new();
    process
        .stdout
        .take()
        .ok_or(FAILED)?
        .take(2_097_153)
        .read_to_end(&mut result)
        .await
        .map_err(|_| FAILED)?;
    if result.len() > 2_097_152 || !process.wait().await.map_err(|_| FAILED)?.success() {
        return Err(FAILED.into());
    }
    let decoded: Value = serde_json::from_slice(&result).map_err(|_| FAILED)?;
    let result: Vec<String> =
        serde_json::from_value(decoded["texts"].clone()).map_err(|_| FAILED)?;
    if result.len() != texts.len()
        || result
            .iter()
            .any(|text| text.trim().is_empty() || text.len() > 100_000)
    {
        return Err(FAILED.into());
    }
    Ok(result)
}
