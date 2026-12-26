//! Bind imported API connections to supported Chat Completions transports.
use super::*;
use zentrale_engine::provider;

pub(super) fn activate(store: &mut Store) -> database::Result<()> {
    let imported = store
        .db
        .prepare(
            "SELECT id,data FROM model_catalog WHERE kind='provider' AND parent_id=''
         AND coalesce(owner_id,'')='' AND data->>'nativeEndpoint' IS NULL
         AND coalesce(data->>'catalogStatus','')<>'disconnected' AND data->>'credential'<>''",
        )?
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                Zeroizing::new(row.get::<_, String>(1)?),
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, raw) in imported {
        if !managed(&id) || id == PRIMARY {
            continue;
        }
        let mut old: Value = serde_json::from_str(&raw)?;
        let kind = text(&old, "kind");
        let auth = text(&old, "authMode");
        let Some(profile) = provider::profile(kind) else {
            continue;
        };
        if !(matches!(
            kind,
            "openai" | "openrouter" | "redpill" | "nearai" | "privatemode"
        ) && (auth == "api" || (kind == "openrouter" && auth == "browser"))
            && text(&old, "baseUrl").trim_end_matches('/') == profile.endpoint)
        {
            continue;
        }
        let released = store.db.prepare(
            "SELECT model_id FROM released_models WHERE provider_id=? ORDER BY position LIMIT 1000",
        )?.query_map([&id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let Some((model, others)) = released.split_first() else {
            continue;
        };
        let mut endpoint = Endpoint {
            provider: id.clone(),
            name: text(&old, "name").into(),
            url: format!("{}/chat/completions", profile.endpoint),
            model: model.clone(),
            models: others.to_vec(),
            key: String::new(),
        };
        if let Value::String(key) = old["credential"].take() {
            endpoint.key = key;
        }
        if !endpoint.valid() || endpoint.key.is_empty() {
            continue;
        }
        let data = Zeroizing::new(serde_json::to_vec(&endpoint)?);
        store.with_credential(&format!("{EXTRA}{id}"), Some(&data), |db| {
            db.execute(
                "UPDATE model_catalog SET data=json_set(json_remove(data,'$.credential'),'$.nativeEndpoint',?)
                 WHERE kind='provider' AND id=?",
                params![endpoint.destination(),id],
            )?;
            db.execute(
                "UPDATE discovered_models SET data=json_set(data,'$.discovered',1) WHERE provider_id=?",
                [&id],
            )?;
            models::install(db, &endpoint, "")
        })?;
    }
    Ok(())
}
