//! A selection is a preference, never a remote allocation or a grant.
//! Only the owner can select a target. Personal targets cannot be delegated.
use super::*;
use std::collections::HashSet;
pub(crate) mod declarative;
mod pool_config;
pub use pool_config::configuration;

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
        WHERE ?2='machine' AND t.kind='machine' AND j.value=?3
        UNION ALL SELECT 1 FROM targets t,json_each(t.data,'$.machines') m,json_each(m.value,'$.jumps') j
        WHERE ?2='machine' AND t.kind='pool' AND j.value=?3)",
        params![format!("{kind}:{key}"), kind, key],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?)
}

pub fn remove(db: &Connection, user: &Value, args: &Value) -> Result<Vec<String>> {
    let (kind, key) = (text(args, "kind"), text(args, "id"));
    if !matches!(kind, "machine" | "pool") || !config::valid_id(key) {
        return Err(UNKNOWN.into());
    }
    let tx = db.unchecked_transaction()?;
    let data = owned(&tx, kind, key, user)?;
    if references(&tx, kind, key)?.1 {
        return Err("Diese Maschine wird als Jump-Host verwendet. Ändere zuerst die SSH-Route der betroffenen Maschinen.".into());
    }
    let mut paused = release_chats(&tx, &format!("{kind}:{key}"), None)?;
    if kind == "machine" {
        let owner = text(&data, "ownerId");
        let pools = chat::rows(
            &tx,
            "SELECT p.data FROM targets p WHERE p.kind='pool' AND coalesce(p.owner_id,'')=?1
             AND EXISTS (SELECT 1 FROM json_each(p.data,'$.memberIds') WHERE value=?2)",
            [owner, key],
        )?;
        for mut pool in pools {
            let members = pool["memberIds"].as_array_mut().ok_or(UNKNOWN)?;
            members.retain(|member| member != key);
            if let Some(previous) = pool["legacyMemberIds"].as_array_mut() {
                previous.retain(|member| member != key);
            }
            let _ = pool.as_object_mut().unwrap().remove("configurationYaml");
            let id = text(&pool, "id");
            tx.execute(
                "UPDATE targets SET data=?2 WHERE kind='pool' AND id=?1",
                params![id, pool],
            )?;
            let remaining = named_machines(&tx, &pool["memberIds"], owner)?
                .iter()
                .filter_map(|row| workspace::Machine::load(&tx, row).ok())
                .map(|machine| machine.member_id())
                .collect();
            paused.extend(release_chats(&tx, &format!("pool:{id}"), Some(&remaining))?);
        }
    }
    identity::target_keys::delete(&tx, kind, &data)?;
    tx.execute("DELETE FROM targets WHERE kind=? AND id=?", [kind, key])?;
    if kind == "machine" {
        declarative::invalidate(&tx, text(&data, "ownerId"))?;
    }
    tx.commit()?;
    Ok(paused)
}

fn release_chats(
    db: &Connection,
    target: &str,
    remaining: Option<&HashSet<String>>,
) -> Result<Vec<String>> {
    let chats = chat::rows(
        db,
        "SELECT data FROM conversations WHERE kind='agent' AND data->>'preferredTarget'=?",
        [target],
    )?;
    let mut paused = Vec::new();
    for chat in chats {
        let id = text(&chat, "id");
        let preferred = text(&chat, "preferredMember");
        let binding = if let Some(members) = remaining.filter(|members| !members.is_empty()) {
            let member = workspaces::selected(db, id, target, preferred)?
                .unwrap_or_else(|| preferred.to_owned());
            (member.is_empty() || members.contains(&member)).then_some(member)
        } else {
            None
        };
        let (next_target, next_member) = binding.as_deref().map_or(("", ""), |m| (target, m));
        if next_target != target || next_member != preferred {
            db.execute(
                "UPDATE conversations SET data=json_set(data,'$.preferredTarget',?2,'$.preferredMember',?3)
                 WHERE kind='agent' AND id=?1",
                [id, next_target, next_member],
            )?;
        }
        if binding.is_none() {
            // Release the placement association. Keep the disk inventory.
            db.execute(
                "UPDATE placements SET data=json_remove(data,'$.target')
                 WHERE kind='chat_workspace' AND parent_id=?1 AND data->>'target'=?2",
                [id, target],
            )?;
        }
        if !lifecycle::imported(&chat)
            && (text(&chat, "status") == "waiting" || lifecycle::busy(db, id)?)
        {
            turns::pause(db, id)?;
            paused.push(id.to_owned());
        }
    }
    Ok(paused)
}

pub fn configure(db: &Connection, user: &Value, op: &str, args: &Value) -> Result<Value> {
    let input = &args["input"];
    let kind = match op {
        "saveMachine" => "machine",
        "savePool" => "pool",
        _ => return Err(UNKNOWN.into()),
    };
    let key = text(input, "id");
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
    let owner = text(input, "ownerId");
    if scope(user, !owner.is_empty())? != owner || exists && text(&data, "ownerId") != owner {
        return Err(UNKNOWN.into());
    }
    data["id"] = key.into();
    data["ownerId"] = owner.into();
    if kind == "machine" {
        if data["sshKeys"].is_object() && data["keyId"] != input["keyId"] {
            return Err("Diese Maschine verwendet automatisch verwaltete SSH-Schlüssel.".into());
        }
        data["name"] = config::display_name(text(input, "name"))
            .ok_or("Ungültiger Name")?
            .into();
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
        let previous = chat::project(&data, "memberIds machines");
        pool_config::update(&tx, input, &mut data, exists)?;
        if in_use && previous != chat::project(&data, "memberIds machines") {
            check_pool_placements(&tx, &data)?;
        }
    }
    tx.execute("INSERT INTO targets(kind,id,data,created_at) VALUES (?,?,?,?) ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data",params![kind,key,data,timestamp(&tx)?])?;
    if kind == "machine" {
        declarative::invalidate(&tx, owner)?;
    }
    tx.commit()?;
    Ok(json!(true))
}

fn check_pool_placements(db: &Connection, data: &Value) -> Result<()> {
    let target = format!("pool:{}", text(data, "id"));
    let members = pool_members(db, data)?
        .iter()
        .map(|peer| workspace::Machine::load(db, peer).map(|m| m.member_id()))
        .collect::<Result<HashSet<_>>>()?;
    let bound = chat::rows(
        db,
        "SELECT json_object('id',id,'member',data->>'preferredMember') FROM conversations
                     WHERE kind='agent' AND data->>'preferredTarget'=?",
        [&target],
    )?;
    for chat in bound {
        let preferred = text(&chat, "member");
        let actual = workspaces::selected(db, text(&chat, "id"), &target, preferred)?;
        let selected = actual.as_deref().unwrap_or(preferred);
        if !members.contains(selected) {
            return Err(BUSY.into());
        }
    }
    Ok(())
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
    let members = pool_members(db, &data)?;
    if members.is_empty() {
        return Err(UNKNOWN.into());
    }
    Ok(members)
}

fn pool_members(db: &Connection, data: &Value) -> Result<Vec<Value>> {
    if let Some(ids) = data["memberIds"].as_array() {
        let mut machines = named_machines(db, &data["memberIds"], text(data, "ownerId"))?;
        if machines.len() != ids.len() {
            return Err(UNKNOWN.into());
        }
        for peer in &mut machines {
            if data["sshKeys"].is_object() {
                if data["legacyMemberIds"]
                    .as_array()
                    .is_some_and(|ids| ids.contains(&peer["id"]))
                {
                    peer["fallbackKeys"] = peer["sshKeys"].clone();
                    peer["fallbackKeyId"] = peer["keyId"].clone();
                }
                peer["sshKeys"] = data["sshKeys"].clone();
                peer["keyId"] = data["keyId"].clone();
                peer["poolId"] = data["id"].clone();
            } else if !data["keyId"].is_null() {
                peer["keyId"] = data["keyId"].clone();
                peer["poolId"] = data["id"].clone();
                peer.as_object_mut().ok_or(UNKNOWN)?.remove("sshKeys");
            }
            peer["poolKnownHosts"] = data["knownHosts"].clone();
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
        peer["legacyPoolId"] = data["id"].clone();
        if data["sshKeys"].is_object() {
            peer["sshKeys"] = data["sshKeys"].clone();
            peer["poolKnownHosts"] = data["knownHosts"].clone();
        }
    }
    Ok(peers)
}

fn named_machines(db: &Connection, ids: &Value, owner: &str) -> Result<Vec<Value>> {
    chat::rows(
        db,
        "SELECT t.data FROM json_each(?1) m JOIN execution_targets t ON t.id=m.value
         WHERE t.kind='machine' AND coalesce(t.owner_id,'')=?2 ORDER BY m.key",
        params![ids, owner],
    )
}

pub fn probes(db: &Connection, user: &Value, kind: &str, key: &str) -> Result<Vec<Value>> {
    let data = owned(db, kind, key, user)?;
    if kind == "machine" {
        return Ok(vec![data]);
    }
    pool_members(db, &data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_a_pool_member_detaches_its_workspace_but_preserves_the_pool() {
        let directory = tempfile::tempdir().unwrap();
        let db = crate::database::prepare(&directory.path().join("zentrale.sqlite")).unwrap();
        let owner = json!({"id":"owner","role":"user"});
        let mut machines = Vec::new();
        for id in ["first", "second"] {
            let machine = json!({
                "id":id,"name":id,"ownerId":"owner","host":format!("{id}.test"),
                "user":"runner","keyId":1,"sandbox":"microvm",
            });
            db.execute(
                "INSERT INTO targets(kind,id,data) VALUES ('machine',?,?)",
                params![id, machine],
            )
            .unwrap();
            machines.push(workspace::Machine::load(&db, &machine).unwrap().member_id());
        }
        db.execute(
            "INSERT INTO targets(kind,id,data) VALUES ('pool','both',?)",
            [json!({"id":"both","ownerId":"owner","memberIds":["first","second"]})],
        )
        .unwrap();
        for (id, status) in [("detached", "running"), ("kept", "idle")] {
            db.execute(
                "INSERT INTO conversations(kind,id,data) VALUES ('agent',?,?)",
                params![
                    id,
                    json!({
                        "id":id,"role":"main","chatOwnerId":"owner","name":id,"status":status,
                        "providerId":"native","nativeEndpoint":"fixture",
                        "preferredTarget":"pool:both","preferredMember":machines[1],
                    })
                ],
            )
            .unwrap();
        }
        workspaces::track(
            &db,
            "detached",
            "owner",
            &machines[0],
            "pool:both",
            &json!({"host":"first.test"}),
        )
        .unwrap();
        let deletion = json!({"kind":"machine","id":"first"});
        assert!(remove(&db, &json!({"id":"other","role":"admin"}), &deletion).is_err());
        assert_eq!(remove(&db, &owner, &deletion).unwrap(), ["detached"]);
        assert_eq!(members(&db, "pool", "both").unwrap()[0]["id"], "second");
        let state = |id| {
            db.query_row(
                "SELECT data FROM conversations WHERE kind='agent' AND id=?",
                [id],
                |r| r.get::<_, Value>(0),
            )
            .unwrap()
        };
        assert_eq!(state("detached")["preferredTarget"], "");
        assert_eq!(state("detached")["status"], "stopped");
        assert_eq!(state("kept")["preferredTarget"], "pool:both");
        assert_eq!(state("kept")["preferredMember"], machines[1]);
        assert!(
            workspaces::selected(&db, "detached", "pool:both", &machines[1])
                .unwrap()
                .is_none()
        );
        assert_eq!(
            workspaces::list(&db, "owner").unwrap()[0]["host"],
            "first.test"
        );
    }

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
        assert!(remove(&db, &owner, &json!({"kind":"machine","id":"jump"})).is_err());
        assert_eq!(owned(&db, "machine", "jump", &owner).unwrap()["keyId"], 2);
    }
}
