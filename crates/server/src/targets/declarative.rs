//! Reconcile scoped YAML with the execution targets and encrypted SSH logins.
use super::*;
use identity::target_keys::{self, Pair};
use pool_config::{MACHINE_FIELDS, document, fields};

const STALE: &str = "Die Konfiguration wurde geändert. Lade die aktuelle Fassung neu.";
const INVALID: &str = "Erwarte ein YAML-Dokument mit einer machines-Liste.";

fn setting(owner: &str) -> String {
    format!("native-machine-yaml/{owner}")
}

pub(super) fn invalidate(db: &Connection, owner: &str) -> Result<()> {
    db.execute("DELETE FROM settings WHERE name=?", [setting(owner)])?;
    Ok(())
}

fn entries(db: &Connection, kind: &str, owner: &str) -> Result<Vec<Value>> {
    chat::rows(
        db,
        "SELECT data FROM targets WHERE kind=? AND coalesce(owner_id,'')=? AND parent_id='' ORDER BY id",
        [kind, owner],
    )
}

fn machine_source(db: &Connection, owner: &str, machines: &[Value]) -> Result<String> {
    if let Some(yaml) = db
        .query_row(
            "SELECT value FROM settings WHERE name=?",
            [setting(owner)],
            |row| row.get(0),
        )
        .optional()?
    {
        return Ok(yaml);
    }
    let rows = machines
        .iter()
        .map(|machine| {
            let mut row = fields(machine, MACHINE_FIELDS, true)?;
            if row["known_hosts"].is_null() {
                row["known_hosts"] = match workspace::legacy_host_trust(db, machine) {
                    Ok(pins) => pins.into(),
                    Err(Error::Invalid(_)) if text(machine, "host").is_empty() => "".into(),
                    Err(e) => return Err(e),
                };
            }
            Ok(row)
        })
        .collect::<Result<Vec<_>>>()?;
    serde_yaml_ng::to_string(&json!({"machines":rows})).map_err(|_| Error::Internal)
}

fn response(yaml: &str, targets: impl IntoIterator<Item = Value>) -> Value {
    let keys: Vec<_> = targets
        .into_iter()
        .map(|target| chat::project(&target, "id name sshKeys"))
        .collect();
    json!({"yaml":yaml,"revision":accounts::digest(yaml),"keys":keys})
}

fn provision(store: &mut Store, kind: &str, target: &mut Value) -> Result<Option<Pair>> {
    let pair = target_keys::provision(store, kind, target)?;
    if let Some(pair) = &pair {
        target["sshKeys"] = pair.public.clone();
    }
    Ok(pair)
}

fn persist(db: &Connection, kind: &str, data: &Value, pair: Option<Pair>) -> Result<()> {
    if db.execute(
        "INSERT INTO targets(kind,id,data,created_at) VALUES (?,?,?,?)
         ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data
         WHERE coalesce(targets.owner_id,'')=coalesce(excluded.owner_id,'') AND targets.parent_id=''",
        params![kind, text(data,"id"), data, timestamp(db)?],
    )? != 1 {
        return Err(UNKNOWN.into());
    }
    if let Some(pair) = pair {
        pair.save(db)?;
    }
    Ok(())
}

pub fn machines(store: &mut Store, user: &Value, args: &Value) -> Result<Value> {
    let owner = scope(user, args["personal"] == true)?;
    let mut machines = entries(&store.db, "machine", owner)?;
    let yaml = machine_source(&store.db, owner, &machines)?;
    let prepared = machines
        .iter_mut()
        .map(|machine| provision(store, "machine", machine))
        .collect::<Result<Vec<_>>>()?;
    let tx = store.db.transaction()?;
    for (machine, pair) in machines.iter().zip(prepared) {
        if pair.is_some() {
            persist(&tx, "machine", machine, pair)?;
        }
    }
    tx.commit()?;
    Ok(response(&yaml, machines))
}

// Keep comments, block scalars, anchors and formatting from the expert editor.
// Only accept an append if decoding the result preserves every existing entry.
fn append_machine(source: &str, machine: &Value) -> Result<Value> {
    const MANUAL: &str = "Diese Konfiguration bitte im YAML-Editor ergänzen.";
    let mut expected: Value = serde_yaml_ng::from_str(source).map_err(|_| INVALID)?;
    let entries = expected["machines"].as_array_mut().ok_or(INVALID)?;
    let mut output = if entries.is_empty() {
        if !source.contains("machines: []") {
            return Err(MANUAL.into());
        }
        source.replacen("machines: []", "machines:", 1)
    } else {
        source.to_owned()
    };
    let indent = source
        .lines()
        .find(|line| line.trim_start().starts_with("- "))
        .map_or("  ", |line| &line[..line.len() - line.trim_start().len()]);
    if !output.ends_with('\n') {
        output.push('\n');
    }
    let addition = serde_yaml_ng::to_string(&[machine]).map_err(|_| INVALID)?;
    for line in addition.lines() {
        output.push_str(indent);
        output.push_str(line);
        output.push('\n');
    }
    entries.push(machine.clone());
    if serde_yaml_ng::from_str::<Value>(&output).ok().as_ref() != Some(&expected) {
        return Err(MANUAL.into());
    }
    Ok(output.into())
}

pub fn save_machines(
    store: &mut Store,
    user: &Value,
    args: &Value,
) -> Result<(Value, Vec<String>)> {
    let owner = scope(user, args["personal"] == true)?;
    let old = entries(&store.db, "machine", owner)?;
    let source = machine_source(&store.db, owner, &old)?;
    if accounts::digest(&source) != text(args, "revision") {
        return Err(STALE.into());
    }
    let appended;
    let input = if let Some(machine) = args.get("appendMachine") {
        appended = append_machine(&source, machine)?;
        &appended
    } else {
        &args["yaml"]
    };
    let (yaml, doc) = document(input)?;
    let items = doc
        .as_object()
        .filter(|doc| doc.len() == 1)
        .and_then(|doc| doc.get("machines"))
        .and_then(Value::as_array)
        .filter(|items| items.len() <= 128)
        .ok_or(INVALID)?;
    let mut ids = HashSet::new();
    let mut changed_endpoints = HashSet::new();
    let mut prepared = Vec::new();
    for item in items {
        let mut data = fields(item, MACHINE_FIELDS, false)?;
        let id = text(&data, "id").to_owned();
        if !config::valid_id(&id) || !ids.insert(id.clone()) {
            return Err("Jede Maschine braucht eine gültige, eindeutige ID.".into());
        }
        if data["name"].is_null() {
            data["name"] = id.as_str().into();
        }
        if data["port"].is_null() {
            data["port"] = 22.into();
        }
        if data["sandbox"].is_null() {
            data["sandbox"] = "microvm".into();
        }
        if data["knownHosts"].is_null() {
            data["knownHosts"] = "".into();
        }
        workspace::known_hosts(&data["knownHosts"])?;
        config::machine(&data, false)
            .map_err(|(field, error)| Error::InvalidDetail(format!("{id} · {field}: {error}")))?;
        data["ownerId"] = owner.into();
        if let Some(previous) = old.iter().find(|m| m["id"] == id) {
            if previous["host"] != data["host"]
                || previous["user"] != data["user"]
                || previous["port"].as_u64().unwrap_or(22) != data["port"]
            {
                if store.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM conversations WHERE kind='agent' AND data->>'preferredTarget'=?)",
                    [format!("machine:{id}")],
                    |row| row.get::<_, bool>(0),
                )? {
                    return Err(BUSY.into());
                }
                changed_endpoints.insert(id);
            }
            data["keyId"] = previous["keyId"].clone();
            data["sshKeys"] = previous["sshKeys"].clone();
        }
        let pair = provision(store, "machine", &mut data)?;
        prepared.push((data, pair));
    }
    let tx = store.db.transaction()?;
    let mut machines = Vec::new();
    for (data, pair) in prepared {
        persist(&tx, "machine", &data, pair)?;
        machines.push(data);
    }
    let mut paused = Vec::new();
    let mut removed = Vec::new();
    for previous in &old {
        let id = text(previous, "id");
        if !ids.contains(id) {
            removed.push(id);
            paused.extend(release_chats(&tx, &format!("machine:{id}"), None)?);
            target_keys::delete(&tx, "machine", previous)?;
            tx.execute("DELETE FROM targets WHERE kind='machine' AND id=?", [id])?;
        } else if previous["jumpHostOnly"] != true
            && machines
                .iter()
                .any(|m| m["id"] == id && m["jumpHostOnly"] == true)
        {
            paused.extend(release_chats(&tx, &format!("machine:{id}"), None)?);
        }
    }
    for machine in &machines {
        workspace::validate_machine(&tx, machine)?;
    }
    for pool in entries(&tx, "pool", owner)? {
        if let Some(ids) = pool["memberIds"].as_array() {
            if named_machines(&tx, &pool["memberIds"], owner)?.len() != ids.len() {
                return Err(Error::InvalidDetail(format!(
                    "Der Pool {} verweist noch auf eine entfernte Maschine oder einen Jump-Host.",
                    text(&pool, "name")
                )));
            }
            if ids
                .iter()
                .filter_map(Value::as_str)
                .any(|id| changed_endpoints.contains(id))
            {
                check_pool_placements(&tx, &pool)?;
            }
        }
        if pool["machines"]
            .as_array()
            .is_some_and(|peers| peers.iter().any(|p| p["jumps"].is_array()))
        {
            for peer in pool_members(&tx, &pool)? {
                workspace::validate_machine(&tx, &peer)?;
            }
        }
    }
    // Validate the full plan first. Drop the transaction without waking any
    // runners until the caller confirms exactly the IDs that will disappear.
    if !removed.is_empty() && args["confirmRemoval"] != json!(removed) {
        return Ok((json!({"remove":removed}), Vec::new()));
    }
    tx.execute("INSERT INTO settings(name,value) VALUES (?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value", (setting(owner),yaml))?;
    tx.commit()?;
    Ok((response(yaml, machines), paused))
}

fn provision_pool(store: &mut Store, pool: &mut Value, existing: bool) -> Result<Option<Pair>> {
    if existing
        && !pool["sshKeys"].is_object()
        && pool["keyId"].is_null()
        && pool["memberIds"].is_array()
    {
        pool["legacyMemberIds"] = pool["memberIds"].clone();
    }
    provision(store, "pool", pool)
}

pub fn pool(store: &mut Store, user: &Value, args: &Value) -> Result<Value> {
    let mut pool = owned(&store.db, "pool", text(args, "id"), user)?;
    let yaml = pool_config::source(&pool)?;
    if let Some(pair) = provision_pool(store, &mut pool, true)? {
        let tx = store.db.transaction()?;
        persist(&tx, "pool", &pool, Some(pair))?;
        tx.commit()?;
    }
    Ok(response(&yaml, [pool]))
}

pub fn save_pool(store: &mut Store, user: &Value, args: &Value) -> Result<Value> {
    let owner = scope(user, args["personal"] == true)?;
    let (yaml, doc) = document(&args["yaml"])?;
    let existing = !text(args, "id").is_empty();
    let id = if existing {
        text(args, "id")
    } else {
        text(&doc, "id")
    };
    if !config::valid_id(id) {
        return Err("Der Pool braucht eine gültige ID.".into());
    }
    let mut pool = if existing {
        owned(&store.db, "pool", id, user)?
    } else {
        let exists: bool = store.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM targets WHERE kind='pool' AND id=?)",
            [id],
            |row| row.get(0),
        )?;
        if exists {
            return Err("Die Pool-ID wird bereits verwendet.".into());
        }
        json!({"id":id,"ownerId":owner})
    };
    if text(&pool, "ownerId") != owner {
        return Err(UNKNOWN.into());
    }
    if existing && accounts::digest(&pool_config::source(&pool)?) != text(args, "revision") {
        return Err(STALE.into());
    }
    let previous = chat::project(&pool, "memberIds machines");
    let pair = provision_pool(store, &mut pool, existing)?;
    let tx = store.db.transaction()?;
    pool_config::update(&tx, &json!({"yaml":yaml}), &mut pool, existing)?;
    if existing && previous != chat::project(&pool, "memberIds machines") {
        check_pool_placements(&tx, &pool)?;
    }
    persist(&tx, "pool", &pool, pair)?;
    tx.commit()?;
    Ok(response(yaml, [pool]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adding_a_machine_preserves_yaml_and_quotes_user_input() {
        let machine = json!({"id":"work","host":"a: b # c","name":"One\n- id: two","port":22});
        for source in [
            "machines: []\n",
            "# saved\nmachines:\n  - id: main # first\n    known_hosts: |\n      host key\n",
            "machines:\n- id: main",
        ] {
            let next = append_machine(source, &machine).unwrap();
            let (yaml, data) = document(&next).unwrap();
            let list = data["machines"].as_array().unwrap();
            if source.contains("main") {
                assert!(yaml.starts_with(source));
                assert_eq!(list.len(), 2);
            } else {
                assert_eq!(list.len(), 1);
            }
            assert_eq!(list.last(), Some(&machine));
        }
    }

    #[test]
    fn complex_flow_documents_stay_in_the_expert_editor() {
        assert!(append_machine("machines: [{id: first}]\n", &json!({"id":"work"})).is_err());
    }
}
