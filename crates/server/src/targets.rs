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
