//! Store counters from completed regular requests, never provider payloads.
use super::*;
use rusqlite::named_params;
use zentrale_engine::usage::{REPORT, SUMMARY};

pub fn counters(provider: &str, model: &Value, purpose: &str, reply: &Value) -> Value {
    let mut entry = chat::project(
        reply,
        "inputTokens outputTokens cachedTokens cacheReadKnown cacheWriteKnown cacheWriteTokens
         cacheWriteLongTokens durationMillis attemptCount",
    );
    entry["tokensKnown"] = reply["usageKnown"].clone();
    entry["providerId"] = provider.into();
    entry["modelId"] = model.clone();
    entry["purpose"] = purpose.into();
    entry["outcome"] = "completed".into();
    // A configured tariff can price these counters before settlement.
    entry["costKnown"] = false.into();
    entry
}

pub fn save(db: &Connection, agent: &str, key: &str, entry: Value, at: &str) -> Result<()> {
    if db.execute(
        "INSERT INTO usage_ledger(kind,id,parent_id,data,created_at)
         SELECT 'usage',?1,id,json_set(?2,'$.attribution',json_object('userId',owner_id,'projectId','')),?3
         FROM conversations WHERE kind='agent' AND id=?4 AND parent_id='' AND valid_owner",
        params![key, entry, at, agent],
    )? != 1 {
        return Err(chat::GONE.into());
    }
    Ok(())
}

pub fn summary(db: &Connection, user: &str, agent: &str) -> Result<Value> {
    chat::access(db, user, agent)?;
    let totals: Value = db.query_row(SUMMARY, [agent], |r| r.get(0))?;
    let recent = chat::rows(
        db,
        "SELECT json_set(data,'$.createdAt',created_at) FROM (
             SELECT data,id,created_at FROM usage_ledger
              WHERE kind='usage' AND parent_id=?1 AND data->>'attemptCount' IS NOT NULL
             UNION ALL
             SELECT data,id,created_at FROM runtime
              WHERE kind='inference_trace' AND parent_id=?1 AND data->>'agentId'=?1
         ) ORDER BY created_at DESC,id DESC LIMIT 20",
        [agent],
    )?;
    let traces: Vec<_> = recent.iter().map(diagnostic).collect();
    Ok(json!({"usageSummary":totals,"inferenceTraces":traces}))
}

fn diagnostic(row: &Value) -> Value {
    let mut trace = chat::project(
        row,
        "createdAt modelId purpose durationMillis attemptCount reasoningLevel
         tokensKnown inputTokens outputTokens cacheReadKnown cachedTokens outcome
         estimatedSystemTokens estimatedToolTokens estimatedConversationTokens
         estimatedRuntimeTokens sharedMessages messageCount prefixChange",
    );
    if let Some(list) = row["attempts"].as_array() {
        trace["attemptCount"] = list.len().into();
        trace["attempts"] = list
            .iter()
            .take(32)
            .map(|a| {
                chat::project(
                    a,
                    "number transport durationMillis sentBytes outcome tokensKnown",
                )
            })
            .collect();
    }
    trace
}

pub fn report(db: &Connection, args: &Value) -> Result<Value> {
    let (from, to) = (text(args, "from"), text(args, "to"));
    let ok: bool = db.query_row(
        "SELECT coalesce(date(?1)=?1 AND date(?2)=?2 AND julianday(?2)-julianday(?1) BETWEEN 1 AND 366,0)",
        [from, to], |r| r.get(0),
    )?;
    if !ok {
        return Err("Wähle einen gültigen Zeitraum.".into());
    }
    let data = chat::rows(
        db,
        REPORT,
        named_params! {
            ":from_day":from,":to_day":to,":initial_user":"initial-admin",
            ":user_filter":text(args,"userId"),":project_filter":text(args,"projectId")
        },
    )?;
    let users = chat::rows(
        db,
        "SELECT json_object('id',id,'name',name,'username',username) FROM users ORDER BY username",
        [],
    )?;
    let projects = chat::rows(
        db,
        "SELECT json_object('id',id,'name',data->>'name') FROM shared_workspaces WHERE kind='project' ORDER BY data->>'name'",
        [],
    )?;
    Ok(
        json!({"usageReport":data,"users":users,"projects":projects,"modelProviders":models::providers(db)?}),
    )
}
