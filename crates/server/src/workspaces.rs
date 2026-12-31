//! Durable inventory of each chat's work directories. The guest lifecycle
//! and the bytes on a remote disk are independent.
use super::*;

const QUERY: &str = "SELECT json_set(w.data,'$.id',w.id,'$.chat',w.parent_id,
    '$.name',coalesce(c.title,w.data->>'chatName'),'$.retired',c.id IS NULL)
    FROM placements w LEFT JOIN conversations c ON c.kind='agent' AND c.id=w.parent_id
    WHERE w.kind='chat_workspace' AND w.id GLOB 'native-workspace/*'";
const MEASUREMENT_BATCH: usize = 64;

pub fn track(
    db: &Connection,
    agent: &str,
    owner: &str,
    member: &str,
    target: &str,
    machine: &Value,
) -> Result<()> {
    let name: String = db.query_row(
        "SELECT title FROM conversations WHERE kind='agent' AND id=?",
        [agent],
        |r| r.get(0),
    )?;
    let key = format!("native-workspace/{agent}/{member}");
    let record = json!({"ownerId":owner,"memberId":member,"chatName":name,"machine":machine,"target":target});
    db.execute(
        "INSERT INTO placements (kind,id,parent_id,data,created_at) VALUES ('chat_workspace',?,?,?,?)
         ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data",
        params![key, agent, record, timestamp(db)?],
    )?;
    Ok(())
}

pub fn selected(
    db: &Connection,
    agent: &str,
    target: &str,
    preferred: &str,
) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT member_id FROM placements
         WHERE kind='chat_workspace' AND parent_id=?1 AND id GLOB 'native-workspace/*'
           AND (data->>'target'=?2 OR (data->>'target' IS NULL AND member_id=?3))
         ORDER BY (data->>'target'=?2) DESC, created_at DESC LIMIT 1",
            params![agent, target, preferred],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn list(db: &Connection, owner: &str) -> Result<Value> {
    let rows = chat::rows(
        db,
        &format!("{QUERY} AND w.account_id=? ORDER BY w.data->>'$.machine.host',c.title,w.id"),
        [owner],
    )?;
    Ok(rows
        .iter()
        .map(|row| {
            json!({
                "id":row["id"], "chat":row["chat"], "name":row["name"],
                "member":row["memberId"],
                "machine":row["machine"]["name"], "host":row["machine"]["host"],
                "retired":row["retired"]==1,
            })
        })
        .collect::<Vec<_>>()
        .into())
}

pub async fn sizes(app: &App, headers: &HeaderMap, args: &Value) -> Result<Value> {
    let rows = {
        let store = app.store()?;
        let owner = app.require(&store.db, headers)?;
        chat::rows(
            &store.db,
            &format!("{QUERY} AND w.account_id=? AND w.member_id=? ORDER BY w.id"),
            [text(&owner, "id"), text(args, "member")],
        )?
    };
    let mut measurements = serde_json::Map::new();
    for batch in rows.chunks(MEASUREMENT_BATCH) {
        let scopes = batch
            .iter()
            .map(|row| accounts::digest(text(row, "chat")))
            .collect::<Vec<_>>();
        let sizes = measure(app, &batch[0]["machine"], &scopes.join(","))
            .await
            .unwrap_or_default();
        for (row, scope) in batch.iter().zip(scopes) {
            measurements.insert(text(row, "id").into(), json!(sizes[&scope].as_u64()));
        }
    }
    Ok(json!({"workspaceSizes":measurements}))
}

// A retained disk must never pick up the credentials of a recreated target.
// Resolve current host trust and jump routes only for the original login,
// owner and endpoint. A migrated named pool can lose its own login on
// deletion while the member login it previously used is still valid.
fn storage_machine(db: &Connection, saved: &Value) -> Result<workspace::Machine> {
    let id = text(saved, "id");
    let pool = [text(saved, "poolId"), text(saved, "legacyPoolId")]
        .into_iter()
        .find(|key| !key.is_empty());
    let (kind, target) = pool.map_or(("machine", id), |key| ("pool", key));
    let matching = |machine: &&Value| {
        machine["id"] == saved["id"]
            && text(machine, "ownerId") == text(saved, "ownerId")
            && machine["host"] == saved["host"]
            && machine["user"] == saved["user"]
            && machine["port"].as_u64().unwrap_or(22) == saved["port"].as_u64().unwrap_or(22)
    };
    let same_login = |current: &Value, keys: &Value, key: &Value| {
        if keys.is_object() {
            current["sshKeys"] == *keys
        } else {
            key.is_u64() && current["keyId"] == *key
        }
    };
    if let Ok(peers) = targets::members(db, kind, target)
        && let Some(peer) = peers.iter().find(matching)
        && same_login(peer, &saved["sshKeys"], &saved["keyId"])
    {
        return workspace::Machine::load(db, peer);
    }
    if !saved["sshKeys"].is_object() {
        return workspace::Machine::load(db, saved);
    }
    if pool.is_some()
        && !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM targets WHERE kind='pool' AND id=?)",
            [target],
            |row| row.get::<_, bool>(0),
        )?
        && let Some(peer) = targets::members(db, "machine", id)?.iter().find(matching)
        && same_login(peer, &saved["fallbackKeys"], &saved["fallbackKeyId"])
    {
        return workspace::Machine::load(db, peer);
    }
    Err("Die ursprüngliche SSH-Verbindung zum Arbeitsverzeichnis ist nicht verfügbar.".into())
}

async fn measure(app: &App, config: &Value, scope: &str) -> Result<Value> {
    const LIMIT: usize = 8 * 1024;
    if config["local"] == true {
        return workspace::Local::storage_request("sizes", scope, LIMIT).await;
    }
    let machine = storage_machine(&app.store()?.db, config)?;
    machine.storage_request(app, "sizes", scope, LIMIT).await
}

pub async fn handle(app: &App, headers: &HeaderMap, request: &Request) -> Result<Value> {
    let clear = request.query == "clearWorkspace";
    let key = text(&request.variables, "id");
    let row = {
        let store = app.store()?;
        let owner = app.require(&store.db, headers)?;
        let row: Value = store
            .db
            .query_row(
                &format!("{QUERY} AND w.account_id=? AND w.id=?"),
                [text(&owner, "id"), key],
                |r| r.get(0),
            )
            .optional()?
            .ok_or("Arbeitsverzeichnis nicht verfügbar.")?;
        if clear && lifecycle::busy(&store.db, text(&row, "chat"))? {
            return Err("Die Unterhaltung läuft noch.".into());
        }
        row
    };
    let result = remote(app, &row, clear).await?;
    if clear && row["retired"] == 1 {
        forget(&app.store()?.db, key)?;
    }
    Ok(json!({request.query.as_str():result}))
}

async fn remote(app: &App, row: &Value, clear: bool) -> Result<Value> {
    if row["machine"]["local"] == true {
        return workspace::Local::storage(text(row, "chat"), clear).await;
    }
    let machine = storage_machine(&app.store()?.db, &row["machine"])?;
    machine.storage(app, text(row, "chat"), clear).await
}

fn forget(db: &Connection, id: &str) -> Result<()> {
    db.execute(
        "DELETE FROM placements WHERE kind='chat_workspace' AND id=?",
        [id],
    )?;
    Ok(())
}

pub async fn clean_retired(app: &App) -> bool {
    // The inventory is the cleanup queue. Keep entries on failed or
    // disconnected hosts so cleanup can retry and the owner can still see them.
    let Ok(rows) = app.store().and_then(|store| {
        chat::rows(
            &store.db,
            &format!("{QUERY} AND c.id IS NULL ORDER BY w.id"),
            [],
        )
    }) else {
        eprintln!("unable to list retired workspaces");
        return true;
    };
    let mut pending = false;
    for row in rows {
        let cleared = remote(app, &row, true)
            .await
            .is_ok_and(|status| status["exists"] == false && status["bytes"] == 0);
        if !cleared
            || app
                .store()
                .and_then(|store| forget(&store.db, text(&row, "id")))
                .is_err()
        {
            pending = true;
        }
    }
    pending
}
