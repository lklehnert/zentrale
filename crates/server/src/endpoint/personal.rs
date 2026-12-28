//! Personal keys never select a URL or release a model. Bind each to the
//! authenticated user and exact configured destination. Keep the installation
//! credential for private sessions and administrator catalog operations.
use super::*;

fn name(provider: &str, owner: &str) -> String {
    format!("native/personal/{provider}/{}", accounts::digest(owner))
}

pub fn key(
    store: &mut Store,
    endpoint: &Endpoint,
    owner: &str,
) -> Result<Option<Zeroizing<String>>> {
    let Some(bytes) = store
        .read(&name(&endpoint.provider, owner))
        .map_err(|_| Error::Internal)?
    else {
        return Ok(None);
    };
    let bytes = Zeroizing::new(bytes);
    let (address, secret) = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|v| v.split_once('\n'))
        .ok_or(Error::Internal)?;
    if address != endpoint.destination() {
        return Err("Die Anbieteradresse hat sich geändert. Bitte den persönlichen API-Schlüssel aktualisieren oder entfernen.".into());
    }
    Ok(Some(Zeroizing::new(secret.to_owned())))
}

pub fn list(config: &ConnectionConfig, store: &mut Store, owner: &str) -> Result<Value> {
    let released = models::released(&store.db, None)?;
    let mut list = Vec::new();
    for provider in models::providers(&store.db, None)? {
        let endpoint = config.provider(text(&provider, "id"), None)?;
        if endpoint.chatgpt() {
            continue;
        }
        let saved = store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM credential_records WHERE name=?)",
            [name(&endpoint.provider, owner)],
            |r| r.get::<_, bool>(0),
        )?;
        if saved
            || released
                .iter()
                .any(|m| m["providerId"] == endpoint.provider)
        {
            let address = endpoint.url.parse::<Uri>().map_err(|_| Error::Internal)?;
            let origin = format!(
                "{}://{}",
                address.scheme_str().ok_or(Error::Internal)?,
                address.authority().ok_or(Error::Internal)?
            );
            list.push(
                json!({"providerId":endpoint.provider,"name":endpoint.provider_name(),
                "origin":origin,"destination":endpoint.destination(),"hasKey":saved}),
            );
        }
    }
    Ok(list.into())
}

pub fn save(
    config: &ConnectionConfig,
    store: &mut Store,
    owner: &str,
    args: &Value,
) -> Result<Value> {
    let endpoint = config.provider(text(args, "providerId"), None)?;
    let destination = endpoint.destination();
    if endpoint.chatgpt() || args["destination"] != destination {
        return Err(INVALID.into());
    }
    let secret = text(args, "key").trim();
    let data = if args["remove"] == true && secret.is_empty() {
        None
    } else {
        if args["remove"] == true
            || secret.is_empty()
            || secret.len() > 4000
            || secret.chars().any(char::is_control)
            || !models::released(&store.db, None)?
                .iter()
                .any(|m| m["providerId"] == endpoint.provider)
        {
            return Err(INVALID.into());
        }
        Some(Zeroizing::new(format!("{destination}\n{secret}")))
    };
    store
        .with_credential(
            &name(&endpoint.provider, owner),
            data.as_ref().map(|s| s.as_bytes()),
            |_| Ok(()),
        )
        .map_err(|_| Error::Internal)?;
    Ok(json!(true))
}
