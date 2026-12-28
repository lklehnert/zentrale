//! Continue an imported chat with its visible history and owned attachments.
//! Inputs are paused until the owner explicitly resumes them on Goose.
use super::*;
use chat::{ZERO, project};

pub fn continued(db: &Connection, owner: &str, original: &Value) -> Result<Option<Value>> {
    if original["continuedBy"] != owner {
        return Ok(None);
    }
    chat::editable(db, owner, text(original, "continuedTo")).map(Some)
}

pub fn prepare(db: &Connection, owner: &str, original: &Value) -> Result<Value> {
    let mut agent = project(original, "name chatPinned");
    if text(&agent, "name").is_empty() {
        agent["name"] = "New chat".into();
    } else {
        agent["chatNamed"] = true.into();
    }
    let mut choice = project(original, "providerId modelId");
    match models::assign(db, &mut agent, &choice, false, Some(owner)) {
        Ok(_) => {}
        Err(Error::Invalid(_)) => choice = Value::Null,
        Err(other) => return Err(other),
    }
    models::defaults(db, owner, &mut agent, &choice)?;
    Ok(agent)
}

pub fn activate(
    db: &Connection,
    user: &Value,
    original: &Value,
    runner: &turns::Runner,
) -> Result<Value> {
    let owner = text(user, "id");
    let key = id()?;
    let mut agent = prepare(db, owner, original)?;
    agent["id"] = json!(key);
    agent["chatOwnerId"] = owner.into();
    agent["projectId"] = "".into();
    agent["role"] = "main".into();
    agent["status"] = "idle".into();
    Network::read(original, "requireVpn")?.apply(&mut agent);
    runner.allowed(db, user, &agent)?;
    if let Some(target) = workspace::default_target(db, user)? {
        workspace::select(db, user, &mut agent, &target)?;
    }
    super::insert(db, owner, &agent, &timestamp(db)?)?;
    copy(db, original, &key, owner)?;
    db.execute(
        "UPDATE conversations SET data=json_set(data,'$.continuedBy',?2,'$.continuedTo',?3)
         WHERE kind='agent' AND id=?1",
        params![text(original, "id"), owner, key],
    )?;
    Ok(agent)
}

fn copy(db: &Connection, original: &Value, agent: &str, owner: &str) -> Result<()> {
    let source = text(original, "id");
    db.execute(
        "INSERT INTO attachments(agent_id,project_id,id,metadata,bytes)
         SELECT ?1,'',id,json_set(metadata,'$.agentId',?1,'$.projectId',''),bytes
         FROM attachments WHERE agent_id=?2 AND project_id=?3",
        params![agent, source, text(original, "projectId")],
    )?;
    let mut cursor = String::new();
    let mut sequence = u64::MAX;
    let mut messages = HashMap::new();
    loop {
        let page = chat::messages(db, source, &cursor, false)?;
        for item in &page {
            let role = text(item, "role");
            if !matches!(role, "user" | "assistant" | "tool") {
                continue;
            }
            let old = text(item, "id");
            let key = format!("{agent}-{sequence:016x}");
            sequence -= 1;
            let mut clean = project(
                item,
                "role content modelName providerBrand createdAt attachments toolName toolCommand activities",
            );
            clean["id"] = json!(key);
            clean["agentId"] = json!(agent);
            if db.execute(
                "INSERT INTO transcript(kind,id,parent_id,data,created_at)
                 SELECT 'message',?1,?2,?3,created_at FROM transcript
                 WHERE kind='message' AND parent_id=?4 AND id=?5",
                params![key, agent, clean, source, old],
            )? != 1
            {
                return Err(GONE.into());
            }
            for (index, mut change) in item["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .cloned()
                .enumerate()
            {
                let id = format!("{key}-{index:04x}");
                change["id"] = json!(id);
                change["messageId"] = json!(key);
                change["agentId"] = json!(agent);
                db.execute(
                    "INSERT INTO transcript(kind,id,parent_id,data,created_at)
                     SELECT 'file_change',?1,?2,?3,created_at FROM transcript
                     WHERE kind='message' AND parent_id=?2 AND id=?4",
                    params![id, agent, change, key],
                )?;
            }
            if role == "user" {
                messages.insert(old.to_owned(), key);
            }
        }
        if page.len() < 100 {
            break;
        }
        cursor = text(page.last().unwrap(), "id").into();
    }

    let pending = rows(
        db,
        "SELECT json_set(data,'$.original',id) FROM work_queue
         WHERE kind='agent_input' AND parent_id=?1 AND data->>'userId'=?2
         AND state IN ('queued','pending','active','paused','blocked') ORDER BY created_at,rowid",
        [source, owner],
    )?;
    if pending.is_empty() {
        return Ok(());
    }
    for old in pending {
        let at = timestamp(db)?;
        let delivered = messages.get(text(&old, "original"));
        let key = delivered.cloned().map_or_else(id, Ok)?;
        let mode = if old["mode"] == "steer" {
            "steer"
        } else {
            "queue"
        };
        let mut files = Vec::new();
        for attachment in old["attachments"].as_array().into_iter().flatten() {
            if let Some(metadata) = db
                .query_row(
                    "SELECT metadata FROM attachments WHERE agent_id=? AND project_id='' AND id=?",
                    [agent, text(attachment, "id")],
                    |row| row.get::<_, Value>(0),
                )
                .optional()?
            {
                files.push(metadata);
            }
        }
        if delivered.is_none() && text(&old, "text").trim().is_empty() && files.is_empty() {
            continue;
        }
        let ids = files
            .iter()
            .map(|file| text(file, "id"))
            .collect::<Vec<_>>();
        let data = json!({"id":key,"agentId":agent,"projectId":"","userId":owner,
            "mode":mode,"status":"paused","text":old["text"],"attachmentIds":ids,"attachments":files,
            "deliveredAt":if delivered.is_some() { &at } else { ZERO },
        });
        db.execute(
            "INSERT INTO work_queue(kind,id,parent_id,data,created_at) VALUES('agent_input',?,?,?,?)",
            params![key, agent, data, at],
        )?;
    }
    db.execute(
        "UPDATE conversations SET data=json_set(data,'$.status','stopped') WHERE kind='agent' AND id=?1
         AND EXISTS(SELECT 1 FROM work_queue WHERE kind='agent_input' AND parent_id=?1 AND state='paused')",
        [agent],
    )?;
    Ok(())
}
