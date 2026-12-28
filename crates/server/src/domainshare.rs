//! Configuration and live authorization for read-only file shares.
use super::*;
use openidconnect::url::Url;

pub(crate) mod client;
mod pdf;

const KIND: &str = "domainshare";
const UNAVAILABLE: &str = "Diese Dateifreigabe ist nicht verfügbar.";
const HTTPS: &str = "Eine HTTPS-Adresse für DomainShare eingeben.";

fn endpoint(raw: &str) -> Result<Url> {
    let raw = raw.trim();
    let url = Url::parse(raw).map_err(|_| HTTPS)?;
    if raw.len() > 1024
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || url.scheme() != "https"
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(HTTPS.into());
    }
    Ok(url)
}

fn credential(id: &str) -> String {
    format!("file_share/{id}")
}

fn get(db: &Connection, id: &str) -> Result<Value> {
    if !config::valid_id(id) {
        return Err(UNAVAILABLE.into());
    }
    db.query_row(
        "SELECT data FROM integrations WHERE kind='file_share' AND id=? AND data->>'protocol'='domainshare'",
        [id],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(UNAVAILABLE.into())
}

fn rows(db: &Connection) -> Result<Vec<Value>> {
    chat::rows(
        db,
        "SELECT json_set(data,'$.id',id,'$.tokenSet',json(iif(EXISTS(SELECT 1
            FROM credential_records WHERE name='file_share/'||integrations.id),'true','false')))
         FROM integrations WHERE kind='file_share' AND data->>'protocol'='domainshare'
         ORDER BY data->>'name' COLLATE NOCASE,id",
        [],
    )
}

fn allows(share: &Value, user: &str) -> bool {
    let contains = |key| {
        share[key]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|id| id == user))
    };
    let restricted = match share["restricted"] {
        Value::Bool(value) => value,
        Value::Null => false,
        _ => return false,
    };
    (share["excludedUserIds"].is_null() || share["excludedUserIds"].is_array())
        && (!restricted || contains("userIds"))
        && !contains("excludedUserIds")
}

pub fn available(db: &Connection, owner: &str) -> Result<Vec<Value>> {
    Ok(rows(db)?
        .into_iter()
        .filter(|share| share["tokenSet"] == true && allows(share, owner))
        .map(|share| chat::project(&share, "id name"))
        .collect())
}

fn read_token(store: &mut Store, id: &str, address: &Url) -> Result<Option<Zeroizing<String>>> {
    let Some(bytes) = store.read(&credential(id)).map_err(|_| Error::Internal)? else {
        return Ok(None);
    };
    #[derive(Deserialize)]
    struct Definition {
        protocol: String,
        endpoint: String,
        password: String,
    }
    let bytes = Zeroizing::new(bytes);
    let definition: Definition = serde_json::from_slice(&bytes).map_err(|_| Error::Internal)?;
    let token = Zeroizing::new(definition.password);
    if definition.protocol != KIND || endpoint(&definition.endpoint).ok().as_ref() != Some(address)
    {
        return Ok(None);
    }
    valid_token(&token)?;
    Ok(Some(token))
}

fn valid_token(token: &str) -> Result<()> {
    if token.is_empty() || token.len() > 2048 || !token.bytes().all(|c| c.is_ascii_graphic()) {
        return Err("Ein gültiges DomainShare-Agent-Token eingeben.".into());
    }
    Ok(())
}

fn draft(store: &mut Store, input: &Value) -> Result<(Value, Url, Zeroizing<String>)> {
    let id = text(input, "id");
    let old = if id.is_empty() {
        Value::Null
    } else {
        get(&store.db, id)?
    };
    let name = text(input, "name").trim();
    if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return Err("Einen Namen für die Dateifreigabe eingeben.".into());
    }
    let address = endpoint(text(input, "endpoint"))?;
    let mut profile = json!({"id":id,"name":name,"protocol":KIND,"endpoint":address.as_str()});
    let mode = text(input, "access");
    let (restricted, allowed, excluded) = match mode {
        "all" => (false, Value::Array(Vec::new()), Value::Array(Vec::new())),
        "allow" => (
            true,
            users(&store.db, &input["accounts"])?,
            Value::Array(Vec::new()),
        ),
        "exclude" => (
            false,
            Value::Array(Vec::new()),
            users(&store.db, &input["accounts"])?,
        ),
        "" if old.is_object() => (
            old["restricted"] == true,
            old["userIds"].clone(),
            old["excludedUserIds"].clone(),
        ),
        _ => return Err("Den Nutzerkreis der Dateifreigabe auswählen.".into()),
    };
    profile["restricted"] = json!(restricted);
    profile["userIds"] = allowed;
    profile["excludedUserIds"] = excluded;
    let raw = text(input, "token");
    let token = if raw.is_empty() && old.is_object() {
        read_token(store, id, &address)?
            .ok_or("Das Agent-Token für diese DomainShare-Adresse erneut eingeben.")?
    } else {
        valid_token(raw)?;
        Zeroizing::new(raw.into())
    };
    Ok((profile, address, token))
}

fn users(db: &Connection, input: &Value) -> Result<Value> {
    let accounts = input
        .as_array()
        .filter(|ids| !ids.is_empty())
        .ok_or("Mindestens ein Konto auswählen.")?;
    let mut ids = Vec::new();
    for id in accounts {
        let id = id
            .as_str()
            .filter(|id| config::valid_id(id))
            .ok_or("Ungültiges Konto.")?;
        if !db.query_row("SELECT EXISTS(SELECT 1 FROM users WHERE id=?)", [id], |r| {
            r.get::<_, bool>(0)
        })? {
            return Err("Ungültiges Konto.".into());
        }
        ids.push(id);
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(json!(ids))
}

fn save(store: &mut Store, input: &Value) -> Result<Value> {
    let (mut share, address, token) = draft(store, input)?;
    if text(&share, "id").is_empty() {
        share["id"] = crate::id()?.into();
    }
    let id = text(&share, "id");
    let secret = Zeroizing::new(
        serde_json::to_vec(&json!({
            "protocol":KIND,"endpoint":address.as_str(),"password":token.as_str()
        }))
        .map_err(|_| Error::Internal)?,
    );
    let created = timestamp(&store.db)?;
    store
        .with_credential(&credential(id), Some(&secret), |db| {
            db.execute(
                "INSERT INTO integrations (kind,id,parent_id,data,created_at)
             VALUES ('file_share',?1,'',?2,?3)
             ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data",
                params![id, share, created],
            )?;
            Ok(())
        })
        .map_err(|_| Error::Internal)?;
    Ok(json!({"id":id}))
}

fn remove(store: &mut Store, id: &str) -> Result<()> {
    get(&store.db, id)?;
    store
        .with_credential(&credential(id), None, |db| {
            db.execute(
                "DELETE FROM integrations WHERE kind='file_share' AND id=?",
                [id],
            )?;
            Ok(())
        })
        .map_err(|_| Error::Internal)
}

fn username(db: &Connection, user: &str) -> Result<String> {
    db.query_row(
        "SELECT username FROM users WHERE id=? AND NOT disabled",
        [user],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(UNAVAILABLE.into())
}

pub async fn manage(app: &App, headers: &HeaderMap, request: &Request) -> Result<Value> {
    let args = &request.variables;
    let (connection, actor) = {
        let mut store = app.store()?;
        let user = app.require(&store.db, headers)?;
        chat::admin(&user)?;
        match request.query.as_str() {
            "domainShares" => {
                let shares: Vec<_> = rows(&store.db)?
                    .iter()
                    .map(|s| {
                        chat::project(
                            s,
                            "id name endpoint restricted userIds excludedUserIds tokenSet",
                        )
                    })
                    .collect();
                let accounts = chat::rows(&store.db,
                    "SELECT json_object('id',id,'username',username,'disabled',json(iif(disabled,'true','false')))
                     FROM users ORDER BY username", [])?;
                return Ok(json!({"domainShares":shares,"accounts":accounts}));
            }
            "saveDomainShare" => {
                let saved = save(&mut store, &args["input"])?;
                app.permissions.send_replace(());
                return Ok(json!({"saveDomainShare":saved}));
            }
            "deleteDomainShare" => {
                remove(&mut store, text(args, "id"))?;
                app.permissions.send_replace(());
                return Ok(json!({"deleteDomainShare":true}));
            }
            "testDomainShare" => {
                let (share, address, token) = draft(&mut store, &args["input"])?;
                let id = text(args, "userId");
                if !allows(&share, id) {
                    return Err(
                        "Ein aktives Konto mit Zugriff auf diese Freigabe auswählen.".into(),
                    );
                }
                let name = username(&store.db, id)?;
                (
                    client::Client::new(address, token, name),
                    text(&user, "id").to_owned(),
                )
            }
            _ => return Err(Error::Internal),
        }
    };
    let roots = connection
        .list(&app.turns.routes, Network::Direct, "", "")
        .await?;
    let store = app.store()?;
    let user = app.require(&store.db, headers)?;
    chat::admin(&user)?;
    if text(&user, "id") != actor {
        return Err(Error::Session);
    }
    Ok(json!({"testDomainShare":{"entries":roots["entries"].as_array().map(Vec::len)}}))
}

pub fn owner(db: &Connection, agent: &str) -> Result<(String, String)> {
    db.query_row(
        "SELECT u.id,u.username FROM active_conversations a JOIN users u ON a.owner_id=u.id AND NOT u.disabled
         WHERE a.id=? AND a.parent_id='' AND a.role='main'",
        [agent],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional()?.ok_or(UNAVAILABLE.into())
}

pub fn connection(store: &mut Store, agent: &str, share: &str) -> Result<client::Client> {
    let (id, name) = owner(&store.db, agent)?;
    let share_config = get(&store.db, share)?;
    if !allows(&share_config, &id) {
        return Err(UNAVAILABLE.into());
    }
    let address = endpoint(text(&share_config, "endpoint"))?;
    let token = read_token(store, share, &address)?.ok_or(UNAVAILABLE)?;
    Ok(client::Client::new(address, token, name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use zentrale_engine::storage::credentials::Resource;

    #[test]
    fn migrated_credentials_and_account_grants_are_enforced() {
        struct Directory(PathBuf);
        impl Drop for Directory {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let directory =
            Directory(env::temp_dir().join(format!("zentrale-share-{}", id().unwrap())));
        std::fs::create_dir(&directory.0).unwrap();
        let path = directory.0.join("db.sqlite");
        let mut store = Store::new(database::prepare(&path).unwrap(), &path, true).unwrap();
        store
            .db
            .execute_batch(
                "
            INSERT INTO users (id,username,name,role,password_hash) VALUES
                ('a','alice','Alice','admin','fixture'),('b','bob','Bob','user','fixture');
        ",
            )
            .unwrap();
        let at = timestamp(&store.db).unwrap();
        for owner in ["a", "b"] {
            store.db.execute(
                "INSERT INTO conversations (kind,id,parent_id,data,created_at) VALUES('agent',?1,'',?2,?3)",
                params![owner, json!({"id":owner,"chatOwnerId":owner,"role":"main","status":"idle"}), at],
            ).unwrap();
        }
        // Historical rows include the full definition in the encrypted record.
        let mut legacy = json!({"id":"legacy","name":"Documents","protocol":"domainshare",
            "endpoint":"https://domainshare.example/","restricted":false,"userIds":null,"excludedUserIds":["b"],
            "bypassVpn":true,"root":"","username":""});
        let public = legacy.to_string();
        legacy["password"] = json!("legacy-fixture-token");
        store
            .change(
                "file_share/legacy",
                Some(legacy.to_string().as_bytes()),
                Resource {
                    kind: "file_share",
                    id: "legacy",
                    parent: "",
                    data: &public,
                    created: &at,
                },
            )
            .unwrap();
        assert_eq!(
            available(&store.db, "a").unwrap(),
            [json!({"id":"legacy","name":"Documents"})]
        );
        assert!(available(&store.db, "b").unwrap().is_empty());
        assert!(connection(&mut store, "a", "legacy").is_ok());
        assert!(connection(&mut store, "b", "legacy").is_err());
        assert!(
            save(
                &mut store,
                &json!({
                    "id":"legacy","name":"Documents","endpoint":"https://other.example/",
                })
            )
            .is_err()
        );
        save(
            &mut store,
            &json!({
                "id":"legacy","name":"Renamed","endpoint":"https://domainshare.example/",
                "access":"allow","accounts":["b"],
            }),
        )
        .unwrap();
        assert!(connection(&mut store, "a", "legacy").is_err());
        assert!(connection(&mut store, "b", "legacy").is_ok());
        store
            .db
            .execute("UPDATE users SET disabled=1 WHERE id='b'", [])
            .unwrap();
        assert!(connection(&mut store, "b", "legacy").is_err());
        remove(&mut store, "legacy").unwrap();
        assert!(store.read("file_share/legacy").unwrap().is_none());
    }
}
