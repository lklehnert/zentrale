//! Admit a regular message exactly once, before any worker is woken.
use super::database::Result;
use crate::{
    attachments::{self, valid_id, Limit},
    receipt,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};
use std::collections::HashSet;

// SQLite answers length(BLOB) from the record header. No attachment bytes
// have to travel through the service just to accept an instruction.
fn files(db: &Connection, agent: &str, project: &str, ids: &Value) -> Result<Vec<Value>> {
    if ids.is_null() {
        return Ok(Vec::new());
    }
    let list = ids.as_array().ok_or("invalid attachment IDs")?;
    if list.len() > attachments::MAX_FILES {
        return Err("at most 30 attachments per message".into());
    }
    if list.is_empty() {
        return Ok(Vec::new());
    }
    let mut seen = HashSet::new();
    if list
        .iter()
        .any(|v| !v.as_str().is_some_and(|id| valid_id(id) && seen.insert(id)))
    {
        return Err("invalid or duplicate attachment ID".into());
    }
    let mut query = db.prepare(
        "SELECT a.metadata FROM json_each(?1) AS f
        CROSS JOIN attachments AS a WHERE a.agent_id=?2 AND a.project_id=?3 AND a.id=f.value
        AND a.metadata->>'agentId'=a.agent_id AND coalesce(a.metadata->>'projectId','')=a.project_id
        AND a.metadata->>'id'=a.id AND a.metadata->>'size'=length(a.bytes)
        ORDER BY f.key",
    )?;
    let mut rows = query.query(params![ids.to_string(), agent, project])?;
    let mut files = Vec::<Value>::with_capacity(list.len());
    while let Some(row) = rows.next()? {
        files.push(serde_json::from_str(row.get_ref(0)?.as_str()?)?);
    }
    if files.len() != list.len() {
        return Err("attachment not found in this conversation".into());
    }
    match attachments::check(files.iter().map(|f| f["size"].as_i64().unwrap_or(-1))) {
        Limit::Allowed => Ok(files),
        Limit::Total => Err("attachments exceed 100 MiB per message".into()),
        _ => Err("attachment exceeds 25 MiB".into()),
    }
}

/// The caller commits both the message and any newly created branch.
pub fn enqueue(
    tx: &Transaction<'_>,
    actor: &str,
    mut input: Value,
    created: &str,
    available: bool,
) -> Result<bool> {
    let field = |k: &str| input[k].as_str().ok_or("invalid input");
    let (id, agent, project) = (field("id")?, field("agentId")?, field("projectId")?);
    let ids = &input["attachmentIds"];
    let status = receipt::admit(
        id,
        field("mode")?,
        field("text")?,
        ids.as_array().map_or(0, Vec::len),
    )?;
    // A permission can change between the HTTP check and this write.
    // Shared machines require write access to every mounted conversation.
    let target =
            "SELECT EXISTS(SELECT 1 FROM authorized_conversations a JOIN users u ON u.id=a.user_id
               WHERE a.id=?1 AND a.parent_id=?2 AND a.user_id=?3 AND NOT u.disabled
               AND a.role='main' AND coalesce(a.data->>'parentId','')=''
               AND a.shared_permission IN ('owner','editor') AND coalesce(a.workspace->>'archived',0)=0)";
    if !tx.query_row(target, [agent, project, actor], |row| row.get::<_, bool>(0))? {
        return Err("conversation unavailable".into());
    }
    let existing = tx
        .query_row(
            "SELECT parent_id,data FROM work_queue WHERE kind='agent_input' AND id=?",
            [id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    if let Some((owner, data)) = existing {
        let previous: Value = serde_json::from_str(&data)?;
        let empty = |v: &Value| v.is_null() || v.as_array().is_some_and(Vec::is_empty);
        if owner != agent
            || ["id", "agentId", "text", "mode"]
                .iter()
                .any(|k| previous[k] != input[k])
            || (previous["attachmentIds"] != *ids
                && !(empty(&previous["attachmentIds"]) && empty(ids)))
        {
            return Err("receipt ID already belongs to another input".into());
        }
        return Ok(false);
    }
    if !available {
        return Err("conversation unavailable".into());
    }
    if id.starts_with("mail-input-") {
        return Err("invalid receipt ID".into());
    }
    // Delivered user messages use the receipt ID as their transcript
    // key. A client cannot claim an existing message, even in another chat.
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM transcript WHERE kind='message' AND id=?)",
        [id],
        |row| row.get::<_, bool>(0),
    )? {
        return Err("this input ID already belongs to a message".into());
    }
    let count: i64 = tx.query_row(
        "SELECT count(*) FROM work_queue
            WHERE kind='agent_input' AND parent_id=? AND state NOT IN ('completed','cancelled')",
        [agent],
        |r| r.get(0),
    )?;
    if count >= receipt::CAPACITY as i64 {
        return Err("message queue is full (100 pending messages)".into());
    }
    let metadata = files(tx, agent, project, ids)?;
    let (agent, id) = (agent.to_owned(), id.to_owned());
    input["attachments"] = Value::Array(metadata);
    input["status"] = json!(status);
    let data = serde_json::to_string(&input)?;
    tx.execute(
        "INSERT INTO work_queue(kind,id,parent_id,data,created_at)
            VALUES('agent_input',?1,?2,?3,?4)",
        params![id, agent, data, created],
    )?;
    tx.execute(
        "INSERT INTO work_queue(kind,id,parent_id,data,created_at)
            VALUES('agent_stop',?1,?1,json_object('agentId',?1,'requested',json('false')),?2)
            ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data,parent_id=excluded.parent_id",
        params![agent, created],
    )?;
    Ok(true)
}
