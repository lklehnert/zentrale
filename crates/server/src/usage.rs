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
         requestStartMillis streamStartMillis firstAnswerMillis verificationStartMillis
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

pub fn report(db: &Connection, args: &Value, owner: Option<&str>) -> Result<Value> {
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
            ":user_filter":owner.unwrap_or_else(|| text(args,"userId")),
            ":project_filter":if owner.is_some() { "" } else { text(args,"projectId") }
        },
    )?;
    let users = chat::rows(
        db,
        "SELECT json_object('id',id,'name',name,'username',username)
         FROM users WHERE ?1 IS NULL OR id=?1 ORDER BY username",
        [owner],
    )?;
    Ok(json!({"usageReport":data,"users":users,"modelProviders":models::providers(db, owner)?}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_reports_preserve_attribution_across_migration_and_ledger_changes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("usage.sqlite");
        let db = database::prepare(&path).unwrap();
        db.execute_batch(
            "DROP TRIGGER usage_daily_insert; DROP TRIGGER usage_daily_delete;
             DROP TRIGGER usage_daily_remove; DROP TRIGGER usage_daily_replace;
             DROP TABLE usage_daily; DROP VIEW usage_facts; DROP INDEX legacy_usage_day;
             PRAGMA user_version=13;
             INSERT INTO conversations(kind,id,data) VALUES ('agent','chat','{\"chatOwnerId\":\"alice\"}');",
        ).unwrap();
        let add = |db: &Connection, key: &str, data: Value| {
            db.execute(
                "INSERT INTO usage_ledger(kind,id,parent_id,created_at,data)
                VALUES ('usage',?1,'chat','2026-12-30 00:01:00',?2)",
                params![key, data],
            )
            .unwrap();
        };
        let row = json!({"attribution":{"userId":"alice"},"inputTokens":12,"cachedTokens":2,"outputTokens":5,
            "cacheWriteTokens":6,"cacheWriteLongTokens":2,"realCost":0.5,"costKnown":true,"estimated":true});
        add(&db, "initial", row.clone());
        add(
            &db,
            "other",
            json!({"attribution":{"userId":"bob","projectId":"team"}}),
        );
        add(&db, "legacy", json!({"inputTokens":1,"cachedTokens":2}));
        add(&db, "anonymous", json!({"attribution":null}));
        drop(db);
        let db = database::prepare(&path).unwrap();
        let args = json!({"from":"2026-12-30","to":"2026-12-31","userId":"bob"});
        let get = |owner| report(&db, &args, owner).unwrap()["usageReport"].clone();
        assert_eq!(get(None)[0]["projectId"], "team");
        let own = get(Some("alice"));
        assert_eq!(own.as_array().unwrap().len(), 1);
        for (key, n) in [
            ("requestCount", 2),
            ("inputTokens", 13),
            ("cachedTokens", 4),
            ("uncachedTokens", 10),
            ("cacheWriteTokens", 6),
            ("cacheWriteLongTokens", 2),
            ("unknownPrices", 1),
            ("estimatedCosts", 1),
        ] {
            assert_eq!(own[0][key], n, "{key}");
        }
        add(&db, "new", row);
        assert_eq!(get(Some("alice"))[0]["realCost"], 1.);
        db.execute("UPDATE usage_ledger SET data=json_set(data,'$.attribution.userId','bob') WHERE id='initial'", []).unwrap();
        db.execute(
            "UPDATE conversations SET data=json_set(data,'$.chatOwnerId','bob')",
            [],
        )
        .unwrap();
        db.execute("UPDATE usage_ledger SET parent_id='' WHERE id='new'", [])
            .unwrap();
        assert_eq!(get(Some("alice"))[0]["requestCount"], 1);
        assert_eq!(get(Some("alice"))[0]["realCost"], 0.5);
        db.execute("DELETE FROM usage_ledger WHERE id='new'", [])
            .unwrap();
        assert_eq!(get(Some("alice")), json!([]));
        assert_eq!(get(None).as_array().unwrap().len(), 2);
    }
}
