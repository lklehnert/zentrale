//! A selection is a preference, never a remote allocation or a grant.
//! Only the owner can select a target. Personal targets cannot be delegated.
use super::*;

pub fn choices(db: &Connection, user: &Value, global_only: bool) -> Result<Vec<Value>> {
    chat::rows(db,
        "SELECT json_object('id',t.id,'kind',t.kind,'name',t.data->>'name')
         FROM execution_targets t WHERE t.id<>'' AND instr(t.id,'/')=0 AND
          ((NOT ?3 AND t.owner_id=?1) OR
           (coalesce(t.owner_id,'')='' AND (?2 OR EXISTS(
             SELECT 1 FROM target_grants g WHERE g.user_id=?1 AND g.kind=t.kind AND g.target_id=t.id))))
         ORDER BY t.data->>'name' COLLATE NOCASE,t.id",
         params![text(user,"id"),user["role"]=="admin",global_only])
}

pub fn validate(db: &Connection, user: &Value, target: &str, global_only: bool) -> Result<()> {
    if !choices(db, user, global_only)?
        .iter()
        .any(|v| format!("{}:{}", text(v, "kind"), text(v, "id")) == target)
    {
        return Err("Diese Maschine oder dieser Pool ist nicht verfügbar.".into());
    }
    Ok(())
}

pub fn grants(db: &Connection, account: &str) -> Result<Vec<Value>> {
    chat::rows(
        db,
        "SELECT json_quote(kind||':'||target_id) FROM target_grants WHERE user_id=? ORDER BY kind,target_id",
        [account],
    )
}

pub fn set_grants(db: &Connection, user: &Value, args: &Value) -> Result<()> {
    let account = text(args, "id");
    let requested = args["targets"].as_array().ok_or("Ungültige Zielliste.")?;
    let tx = db.unchecked_transaction()?;
    let available = choices(&tx, user, true)?;
    let allowed: std::collections::HashSet<_> = available
        .iter()
        .map(|t| format!("{}:{}", text(t, "kind"), text(t, "id")))
        .collect();
    tx.execute("DELETE FROM target_grants WHERE user_id=?", [account])?;
    for target in requested {
        let (kind, id) = target
            .as_str()
            .filter(|s| allowed.contains(*s))
            .and_then(|s| s.split_once(':'))
            .ok_or("Unbekanntes Ziel")?;
        tx.execute(
            "INSERT INTO target_grants VALUES(?,?,?) ON CONFLICT DO NOTHING",
            [account, kind, id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn select(db: &Connection, user: &Value, agent: &mut Value, target: &str) -> Result<()> {
    if !target.is_empty() {
        validate(db, user, target, false)?;
    }
    agent["preferredTarget"] = target.into();
    Ok(())
}

const UNKNOWN: &str = "Maschine oder Pool nicht verfügbar.";
const BUSY: &str = "Das Ziel wird noch von einem Pool oder einer Unterhaltung verwendet.";
pub fn scope(user: &Value, personal: bool) -> Result<&str> {
    if personal {
        return Ok(text(user, "id"));
    }
    if user["role"] == "admin" {
        return Ok("");
    }
    Err(UNKNOWN.into())
}

pub fn machines(db: &Connection, user: &Value, personal: bool) -> Result<Value> {
    let owner = scope(user, personal)?;
    let mut list = identity::keyring(db, owner)?;
    for (kind, key) in [("machine", "machines"), ("pool", "pools")] {
        let entries = chat::rows(
            db,
            "SELECT data FROM targets WHERE kind=? AND coalesce(owner_id,'')=? ORDER BY data->>'name' COLLATE NOCASE",
            [kind, owner],
        )?;
        list[key]=entries.iter().map(|m|chat::project(m,"id name ownerId host user port jumps jumpHostOnly workspaceRoot keyId properties gpuDevices singleUser containers sandbox microVMCommand memberIds")).collect();
    }
    Ok(list)
}

fn owned(db: &Connection, kind: &str, key: &str, user: &Value) -> Result<Value> {
    let data: Value = db
        .query_row(
            "SELECT data FROM targets WHERE kind=? AND id=? AND parent_id=''",
            [kind, key],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(UNKNOWN)?;
    let owner = text(&data, "ownerId");
    if scope(user, !owner.is_empty())? != owner {
        return Err(UNKNOWN.into());
    }
    Ok(data)
}

fn references(db: &Connection, kind: &str, key: &str) -> Result<(bool, bool)> {
    Ok(db.query_row(
        "SELECT EXISTS(
        SELECT 1 FROM conversations WHERE kind='agent' AND data->>'preferredTarget'=?1
        UNION ALL SELECT 1 FROM targets t,json_each(t.data,'$.memberIds') m
        WHERE ?2='machine' AND t.kind='pool' AND m.value=?3), EXISTS(
        SELECT 1 FROM targets t,json_each(t.data,'$.jumps') j
        WHERE ?2='machine' AND t.kind='machine' AND j.value=?3)",
        params![format!("{kind}:{key}"), kind, key],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

pub fn configure(db: &Connection, user: &Value, op: &str, args: &Value) -> Result<Value> {
    let input = &args["input"];
    let deleting = op == "deleteResource";
    let kind = match op {
        "saveMachine" => "machine",
        "savePool" => "pool",
        "deleteResource" if matches!(text(args, "kind"), "machine" | "pool") => text(args, "kind"),
        _ => return Err(UNKNOWN.into()),
    };
    let key = text(if deleting { args } else { input }, "id");
    if !config::valid_id(key) {
        return Err(UNKNOWN.into());
    }
    let tx = db.unchecked_transaction()?;
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM targets WHERE kind=? AND id=?)",
        [kind, key],
        |r| r.get(0),
    )?;
    let mut data = if exists {
        owned(&tx, kind, key, user)?
    } else {
        json!({})
    };
    let (in_use, jump) = if exists {
        references(&tx, kind, key)?
    } else {
        (false, false)
    };
    if deleting {
        if !exists {
            return Err(UNKNOWN.into());
        }
        if in_use || jump {
            return Err(BUSY.into());
        }
        tx.execute("DELETE FROM targets WHERE kind=? AND id=?", [kind, key])?;
    } else {
        let owner = text(input, "ownerId");
        if scope(user, !owner.is_empty())? != owner || exists && text(&data, "ownerId") != owner {
            return Err(UNKNOWN.into());
        }
        data["id"] = key.into();
        data["name"] = config::display_name(text(input, "name"))
            .ok_or("Ungültiger Name")?
            .into();
        data["ownerId"] = owner.into();
        if kind == "machine" {
            if in_use {
                return Err(BUSY.into());
            }
            // Dependent routes resolve this entry by ID on each connection.
            // They can use updated SSH settings as long as their hop is direct.
            if jump
                && input["jumps"]
                    .as_array()
                    .is_some_and(|hops| !hops.is_empty())
            {
                return Err("Diese Maschine wird als Jump-Host verwendet und benötigt eine direkte SSH-Verbindung.".into());
            }
            config::machine(input, true).map_err(|_| "Ungültige Maschine.")?;
            workspace::validate_machine(&tx, input)?;
            let ring = identity::keyring(&tx, owner)?;
            if !ring["sshKeys"]
                .as_array()
                .unwrap()
                .iter()
                .any(|k| k["id"] == input["keyId"])
            {
                return Err("Ungültiger SSH-Schlüssel.".into());
            }
            data.as_object_mut().unwrap().extend(chat::project(input,"host user port keyId workspaceRoot jumpHostOnly jumps properties gpuDevices singleUser containers sandbox microVMCommand").as_object().unwrap().clone());
        } else {
            let ids = input["memberIds"]
                .as_array()
                .filter(|v| !v.is_empty() && v.len() <= 128)
                .ok_or("Bitte mindestens eine Maschine auswählen.")?;
            let mut seen = std::collections::HashSet::new();
            let mut members = std::collections::HashSet::new();
            for member in ids {
                let id = member.as_str().ok_or(UNKNOWN)?;
                let m = owned(&tx, "machine", id, user)?;
                if text(&m, "ownerId") != owner || m["jumpHostOnly"] == true || !seen.insert(id) {
                    return Err(UNKNOWN.into());
                }
                if in_use {
                    members.insert(workspace::Machine::load(&tx, &m)?.member_id());
                }
            }
            if in_use {
                let target = format!("pool:{key}");
                let bound = chat::rows(
                    &tx,
                    "SELECT json_object('id',id,'member',data->>'preferredMember') FROM conversations
                     WHERE kind='agent' AND data->>'preferredTarget'=?",
                    [&target],
                )?;
                for chat in bound {
                    let preferred = text(&chat, "member");
                    let actual = workspaces::selected(&tx, text(&chat, "id"), &target, preferred)?;
                    if !members.contains(actual.as_deref().unwrap_or(preferred)) {
                        return Err(BUSY.into());
                    }
                }
            }
            data["memberIds"] = input["memberIds"].clone();
        }
        tx.execute("INSERT INTO targets(kind,id,data,created_at) VALUES (?,?,?,?) ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data",params![kind,key,data,timestamp(&tx)?])?;
    }
    tx.commit()?;
    Ok(json!(true))
}

pub fn members(db: &Connection, kind: &str, key: &str) -> Result<Vec<Value>> {
    let data: Value = db
        .query_row(
            "SELECT data FROM execution_targets WHERE kind=? AND id=?",
            [kind, key],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(UNKNOWN)?;
    if kind == "machine" {
        return Ok(vec![data]);
    }
    if let Some(ids) = data["memberIds"].as_array() {
        let machines = chat::rows(
            db,
            "SELECT t.data FROM json_each(?1) m JOIN execution_targets t ON t.id=m.value
            WHERE t.kind='machine' AND coalesce(t.owner_id,'')=?2 ORDER BY m.key",
            params![data["memberIds"], text(&data, "ownerId")],
        )?;
        if machines.len() != ids.len() || machines.is_empty() {
            return Err(UNKNOWN.into());
        }
        return Ok(machines);
    }
    // Imported pools may contain inline peers. Never borrow another owner's key.
    let mut peers = data["machines"]
        .as_array()
        .filter(|m| !m.is_empty())
        .ok_or(UNKNOWN)?
        .clone();
    for peer in &mut peers {
        if !peer.is_object() {
            return Err(UNKNOWN.into());
        }
        peer["ownerId"] = data["ownerId"].clone();
        peer["keyId"] = data["keyId"].clone();
        peer["legacyPoolId"] = key.into();
    }
    Ok(peers)
}

pub fn probes(db: &Connection, user: &Value, kind: &str, key: &str) -> Result<Vec<Value>> {
    let data = owned(db, kind, key, user)?;
    if kind == "machine" {
        return Ok(vec![data]);
    }
    members(db, kind, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_referenced_jump_host_can_change_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let db = crate::database::prepare(&directory.path().join("zentrale.sqlite")).unwrap();
        let owner = json!({"id":"owner","role":"user"});
        for (account, key) in [("owner", 1), ("owner", 2), ("other", 3)] {
            db.execute(
                "INSERT INTO targets(kind,id,data) VALUES ('ssh_key_name',?,?)",
                params![
                    format!("native-ssh/{key}"),
                    json!({"id":key,"ownerId":account})
                ],
            )
            .unwrap();
        }
        let mut hop = json!({
            "id":"jump","name":"Jump","ownerId":"owner","host":"jump.test","user":"runner",
            "port":22,"keyId":1,"jumpHostOnly":true,
        });
        let worker = json!({
            "id":"worker","name":"Worker","ownerId":"owner","host":"worker.test","user":"runner",
            "port":22,"keyId":1,"sandbox":"microvm","jumps":["jump"],
        });
        for entry in [&hop, &worker] {
            configure(&db, &owner, "saveMachine", &json!({"input":entry})).unwrap();
        }
        hop["keyId"] = 2.into();
        configure(&db, &owner, "saveMachine", &json!({"input":hop})).unwrap();
        assert_eq!(owned(&db, "machine", "jump", &owner).unwrap()["keyId"], 2);
        let worker = owned(&db, "machine", "worker", &owner).unwrap();
        assert_eq!(worker["jumps"], json!(["jump"]));
        workspace::validate_machine(&db, &worker).unwrap();

        hop["keyId"] = 3.into();
        assert!(configure(&db, &owner, "saveMachine", &json!({"input":hop})).is_err());
        hop["keyId"] = 2.into();
        hop["jumps"] = json!(["worker"]);
        assert!(configure(&db, &owner, "saveMachine", &json!({"input":hop})).is_err());
        assert!(
            configure(
                &db,
                &owner,
                "deleteResource",
                &json!({"kind":"machine","id":"jump"})
            )
            .is_err()
        );
        assert_eq!(owned(&db, "machine", "jump", &owner).unwrap()["keyId"], 2);
    }
}
