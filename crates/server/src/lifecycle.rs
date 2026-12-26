//! A branch owns its copy of the dialogue. It shares no queue, credentials,
//! placement or access grants with its source.
use super::*;
use chat::{GONE, rows};
use zentrale_engine::conversations;
use zentrale_engine::storage::inbox;

pub fn imported(a: &Value) -> bool {
    !endpoint::managed(text(a, "providerId"))
        || !a["nativeEndpoint"].is_string()
        || !text(a, "projectId").is_empty()
}

// Only imports may carry a legacy workspace. New conversations and
// branches always belong to one active account.
fn insert(db: &Connection, owner: &str, agent: &Value, at: &str) -> Result<()> {
    if db.execute(
        "INSERT INTO conversations(kind,id,parent_id,data,created_at)
         SELECT 'agent',?1->>'id','',?1,?2 FROM users
         WHERE id=?3 AND disabled=0 AND ?1->>'chatOwnerId'=id
           AND ?1->>'projectId'='' AND ?1->>'role'='main' AND ?1->>'status'='idle'",
        params![agent, at, owner],
    )? != 1
    {
        return Err(GONE.into());
    }
    Ok(())
}

pub fn create(
    db: &Connection,
    user: &Value,
    args: &Value,
    runner: &turns::Runner,
) -> Result<String> {
    let owner = text(user, "id");
    if !text(args, "workspaceId").is_empty() || !text(args, "githubUrl").is_empty() {
        return Err("Diese Konfiguration ist nicht verfügbar.".into());
    }
    let tx = db.unchecked_transaction()?;
    let key = id()?;
    let mut agent = json!({"id":key,"name":"New chat","chatOwnerId":owner,"projectId":"","role":"main",
        "status":"idle","providerId":"native","modelId":"","nativeEndpoint":runner.destination()});
    Network::read(args, "requireVpn")?.apply(&mut agent);
    let source = text(args, "fromConversation");
    if !source.is_empty() {
        let (old, permission, archived, _) = chat::header(&tx, owner, source, "")?;
        if permission != "owner"
            || archived
            || old["role"] != "main"
            || !imported(&old)
            || !args["choice"].is_object()
        {
            return Err(GONE.into());
        }
        let title = text(&old, "name").chars().take(72).collect::<String>();
        agent["name"] = format!("{title} · Kopie").into();
        agent["chatNamed"] = true.into();
        let prior = Network::read(&old, "requireVpn")?;
        if prior != Network::Direct {
            prior.apply(&mut agent);
        }
    }
    models::defaults(&tx, owner, &mut agent, &args["choice"])?;
    let target = match args.get("target") {
        Some(target) => Some(target.as_str().ok_or("Unbekanntes Ziel")?.to_owned()),
        None => workspace::default_target(&tx, user)?,
    };
    if let Some(target) = target {
        workspace::select(&tx, user, &mut agent, &target)?;
    }
    insert(&tx, owner, &agent, &timestamp(&tx)?)?;
    if !source.is_empty() {
        // Copy only the text the owner can see. Keep all identities, tool
        // results, files, queues and access grants on the original chat.
        let page = chat::messages(&tx, source, "", false)?;
        for (index, item) in page.iter().rev().enumerate() {
            let role = text(item, "role");
            let body = text(item, "content");
            if !matches!(role, "user" | "assistant") || body.is_empty() {
                continue;
            }
            let message = format!("{key}-{index:03}");
            let clean = json!({"id":message,"agentId":key,"role":role,"content":body,"createdAt":item["createdAt"]});
            if tx.execute(
                "INSERT INTO transcript(kind,id,parent_id,data,created_at)
                SELECT 'message',?1,?2,?3,created_at FROM transcript
                WHERE kind='message' AND parent_id=?4 AND id=?5 AND role=?6",
                params![message, key, clean, source, text(item, "id"), role],
            )? != 1
            {
                return Err(GONE.into());
            }
        }
    }
    tx.commit()?;
    Ok(key)
}

pub fn branches(db: &Connection, owner: &str, agent: &str) -> Result<Vec<Value>> {
    rows(
        db,
        "WITH family AS (
        SELECT parent_id,coalesce(nullif(data->>'branchRootId',''),id) AS root
        FROM authorized_conversations WHERE user_id=?1 AND id=?2 AND role='main'
        AND coalesce(data->>'parentId','')=''
    )
    SELECT json_object('id',a.id,'name',a.title)
    FROM authorized_conversations a JOIN family f ON f.parent_id=a.parent_id
    WHERE a.user_id=?1 AND a.role='main' AND coalesce(a.data->>'parentId','')=''
    AND (a.id=f.root OR a.data->>'branchRootId'=f.root) ORDER BY a.created_at,a.id",
        [owner, agent],
    )
}

fn native(db: &Connection, owner: &str, agent: &str) -> Result<Value> {
    // Historic placements have no verified cleanup route. Native workspace
    // entries survive deletion until the worker confirms cleanup.
    Ok(db
        .query_row(
            "SELECT a.data FROM active_conversations a WHERE a.id=?1 AND a.parent_id=''
        AND a.owner_id=?2 AND (a.data->>'providerId'='native' OR a.data->>'providerId' GLOB 'native-*')
        AND length(a.data->>'nativeEndpoint')=64
        AND coalesce(a.data->>'executionTarget','')=''
        AND NOT EXISTS(SELECT 1 FROM placements WHERE (id=?1 OR parent_id=?1)
            AND NOT (kind='chat_workspace' AND id GLOB 'native-workspace/*'))
        AND NOT EXISTS(SELECT 1 FROM targets WHERE parent_id=?1
            AND NOT (kind='repository_binding' AND id GLOB 'native-binding/*'))
        AND NOT EXISTS(SELECT 1 FROM private_ssh_keys WHERE purpose_id=?1)",
            [agent, owner],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(GONE)?)
}

pub fn branch(
    db: &Connection,
    user: &Value,
    args: &Value,
    runner: &turns::Runner,
) -> Result<String> {
    let tx = db.unchecked_transaction()?;
    let owner = text(user, "id");
    let source = text(args, "id");
    let agent = native(&tx, owner, source)?;
    let cut = text(args, "message");
    let edit = args["text"].as_str();
    let branch = id()?;
    let mut new = chat::project(
        &agent,
        "providerId modelId nativeEndpoint requireVpn network reasoningLevel approverModelId approverReasoningLevel approverProviderId approverEndpoint branchRootId preferredTarget preferredMember remoteGoose",
    );
    let name = format!(
        "{} · Zweig",
        text(&agent, "name").chars().take(72).collect::<String>()
    );
    if text(&new, "branchRootId").is_empty() {
        new["branchRootId"] = source.into();
    }
    new.as_object_mut().unwrap().extend(
        json!({
            "id":branch,"role":"main","chatOwnerId":owner,"projectId":"","status":"idle",
            "name":name,"chatNamed":true,"branchMessageId":cut,"branchParentId":source
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    if edit.is_some() {
        runner.allowed(&tx, user, &new)?;
    }
    let at = timestamp(&tx)?;
    insert(&tx, owner, &new, &at)?;
    let mut copied = std::collections::HashSet::new();
    let mut found = false;
    {
        let mut query = tx.prepare(
            "SELECT data,created_at FROM transcript
             WHERE kind='message' AND parent_id=?1 AND (created_at,id)<=(
                 SELECT created_at,id FROM transcript
                 WHERE kind='message' AND parent_id=?1 AND id=?2 AND role='user')
             ORDER BY created_at,id",
        )?;
        let mut entries = query.query([source, cut])?;
        let mut index = 0u64;
        while let Some(row) = entries.next()? {
            let mut item: Value = row.get(0)?;
            if item["agentId"] != source {
                return Err(GONE.into());
            }
            let old = text(&item, "id").to_owned();
            found = old == cut;
            let mut ids = Vec::new();
            for file in item["attachments"].as_array_mut().into_iter().flatten() {
                let key = text(file, "id").to_string();
                if copied.insert(key.clone())
                    && tx.execute(
                        "INSERT INTO attachments(agent_id,project_id,id,metadata,bytes)
                     SELECT ?1,'',id,json_set(metadata,'$.agentId',?1),bytes FROM attachments
                     WHERE agent_id=?2 AND project_id='' AND id=?3 AND metadata->>'agentId'=?2
                     AND metadata->>'id'=id AND metadata->>'size'=length(bytes)",
                        [&branch, source, &key],
                    )? != 1
                {
                    return Err("Anhang nicht mehr verfügbar.".into());
                }
                file["agentId"] = json!(branch);
                ids.push(key);
            }
            if text(&item, "lineageId").is_empty() {
                item["lineageId"] = json!(old);
            }
            if found && let Some(message) = edit {
                let input = json!({"id":id()?,"agentId":branch,"projectId":"","userId":owner,"mode":"steer",
                    "attachmentIds":ids,"text":message,"lineageId":item["lineageId"],"deliveredAt":chat::ZERO});
                inbox::enqueue(&tx, owner, input, &at, true)
                    .map_err(|_| "Ungültige Nachricht oder Anhänge.")?;
                break;
            }
            let key = format!("{branch}-{index:08x}");
            index += 1;
            item["id"] = json!(key);
            item["agentId"] = json!(branch);
            tx.execute(
                "INSERT INTO transcript(kind,id,parent_id,data,created_at) VALUES('message',?,?,?,?)",
                params![key,branch,item,row.get::<_,String>(1)?])?;
            tx.execute(
                "INSERT INTO transcript(kind,id,parent_id,data,created_at)
                 SELECT kind,new_id,?1,json_set(data,'$.id',new_id,'$.messageId',?2,'$.agentId',?1),created_at
                 FROM (SELECT kind,data,created_at,CASE WHEN kind='tool_activity' THEN ?2
                    ELSE ?2||'-'||row_number() OVER (ORDER BY id) END AS new_id
                    FROM transcript WHERE parent_id=?3 AND kind IN ('tool_activity','file_change') AND message_id=?4)",
                params![branch,key,source,old])?;
        }
    }
    if !found {
        return Err("Bitte eine eigene Nachricht auswählen.".into());
    }
    tx.commit()?;
    Ok(branch)
}

pub fn busy(db: &Connection, agent: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM conversations WHERE kind='agent' AND id=?1 AND state='running'
            UNION ALL SELECT 1 FROM work_queue WHERE parent_id=?1 AND recoverable)",
        [agent],
        |r| r.get(0),
    )?)
}

pub fn remove(tx: &rusqlite::Transaction<'_>, owner: &str, agent: &str, stop: bool) -> Result<()> {
    let chat = native(tx, owner, agent)?;
    if !stop && busy(tx, agent)? {
        return Err("Die Unterhaltung läuft noch.".into());
    }
    git_providers::retire(tx, agent, Network::read(&chat, "requireVpn")?)?;
    for cmd in [
        "UPDATE usage_ledger SET parent_id='' WHERE parent_id=?",
        "DELETE FROM transcript WHERE parent_id=?",
        "DELETE FROM work_queue WHERE parent_id=?",
        "DELETE FROM runtime WHERE parent_id=?",
        "DELETE FROM attachments WHERE agent_id=?",
        "DELETE FROM events WHERE agent_id=?",
        "DELETE FROM credential_records WHERE substr(name,1,length(?1)+11)='agent-ssh/'||?1||'/'",
        "DELETE FROM conversations WHERE kind='agent' AND id=?",
    ] {
        tx.execute(cmd, [agent])?;
    }
    Ok(())
}

fn prune(db: &Connection, after: &str) -> Result<(String, bool)> {
    let tx = db.unchecked_transaction()?;
    let (cutoff, unpinned): (String, String) = tx.query_row(
        "SELECT strftime('%Y-%m-%d %H:%M:%f000000+00:00','now',-retention_days||' days'),
         datetime('now',-(retention_days*12)||' hours') FROM conversation_settings",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let candidates = rows(
        &tx,
        conversations::EXPIRED,
        params![after, cutoff, unpinned, 64],
    )?;
    let mut changed = false;
    for entry in &candidates {
        match remove(&tx, text(entry, "owner"), text(entry, "id"), true) {
            Ok(()) => changed = true,
            Err(Error::Invalid(_)) => continue,
            Err(e) => return Err(e),
        }
    }
    tx.commit()?;
    let next = if candidates.len() == 64 {
        text(candidates.last().unwrap(), "id").to_owned()
    } else {
        String::new()
    };
    Ok((next, changed))
}

pub async fn expire(app: &App) -> Result<()> {
    let mut cursor = String::new();
    loop {
        let state = app.clone();
        let (next, changed) = blocking(move || prune(&state.store()?.db, &cursor)).await?;
        if changed {
            app.permissions.send_replace(());
            app.changed.send_replace(());
            app.cleanup.notify_one();
        }
        if next.is_empty() {
            return Ok(());
        }
        cursor = next;
    }
}

pub async fn maintenance(app: App) {
    loop {
        tokio::time::sleep(Duration::from_secs(3600)).await;
        if expire(&app).await.is_err() {
            eprintln!("unable to check conversation expiry");
        }
    }
}

pub async fn cleanup_deleted(app: App) {
    use zentrale_engine::receipt::RETRY_SECONDS;
    let mut attempt = 0;
    loop {
        let (directories, keys) = tokio::join!(
            workspaces::clean_retired(&app),
            git_providers::clean_retired(&app),
        );
        if directories || keys {
            let delay = Duration::from_secs(u64::from(RETRY_SECONDS[attempt]));
            tokio::select! {
                _ = tokio::time::sleep(delay) => {
                    attempt = (attempt + 1).min(RETRY_SECONDS.len() - 1);
                }
                _ = app.cleanup.notified() => attempt = 0,
            }
        } else {
            app.cleanup.notified().await;
            attempt = 0;
        }
    }
}
