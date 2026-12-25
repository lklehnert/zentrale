//! The native engine owns the SQLite schema and the mapping from historical
//! document types. Only these static names are ever used as SQL identifiers.
//! Only reusable runtime statements cross the host boundary.
use serde_json::{json, Value};
use std::collections::BTreeMap;

mod accounts;
#[cfg(any(test, feature = "host"))]
pub mod credentials;
#[cfg(any(test, feature = "host"))]
pub mod database;
#[cfg(any(test, feature = "host"))]
mod inbox;

#[cfg(any(test, feature = "host"))]
pub struct Store {
    db: rusqlite::Connection,
    path: Option<std::path::PathBuf>,
    cipher: Option<aes_gcm::Aes256Gcm>,
}

// Retain the former account flag only as import history. It must not
// become a machine grant, chat grant or administrator role.
fn archive_accounts(schema: &str) -> String {
    format!("INSERT INTO main.imported_settings(name,value)
        SELECT 'historical-project-creation',
            CASE WHEN min(can_create_projects IN (0,1)) THEN json_group_object(id,can_create_projects) END
        FROM {schema}.users HAVING count(*)>0;")
}

// Keep opaque provider fields intact. Derive searchable attributes at write
// time so updating a document and its indexes is one atomic operation.
const DOMAINS: &[(&str, &str, &str)] = &[
    ("conversations", "agent agent_deletion project_deletion_agent", "
        owner_id TEXT AS (data->>'chatOwnerId') STORED,
        role TEXT AS (data->>'role') STORED,
        title TEXT AS (data->>'name') STORED,
        state TEXT AS (data->>'status') STORED,
        pinned INTEGER AS (coalesce(data->>'chatPinned',0)) STORED,
        vpn INTEGER AS (coalesce(data->>'requireVpn',0)) STORED,
        target TEXT AS (data->>'executionTarget') STORED,
        named INTEGER AS (parent_id<>'' OR coalesce(data->>'chatNamed',0)) STORED,
        updated_at TEXT AS (coalesce(data->>'chatUpdatedAt','')) STORED,
        valid_owner INTEGER AS (data->>'id'=id AND (
            (parent_id='' AND coalesce(owner_id,'')<>'' AND role='main'
                AND coalesce(data->>'projectId','')='' AND coalesce(data->>'parentId','')='')
            OR (parent_id<>'' AND coalesce(owner_id,'')='' AND data->>'projectId'=parent_id)
        )) STORED,"),
    ("transcript", "message file_change tool_activity goal_history", "
        conversation_id TEXT AS (parent_id),
        role TEXT AS (data->>'role') STORED,
        message_id TEXT AS (CASE WHEN kind='file_change' THEN coalesce(nullif(data->>'messageId',''),id) ELSE id END),"),
    ("work_queue", "agent_input agent_stop goal job job_stop job_completion job_output agent_worker agent_run question approval goal_review", "
        conversation_id TEXT AS (parent_id),
        state TEXT AS (data->>'status') STORED,
        recoverable INTEGER AS (
            CASE kind
                WHEN 'job' THEN state IN ('running','waiting')
                WHEN 'agent_input' THEN state IN ('pending','queued','active')
                WHEN 'goal' THEN state='active'
                WHEN 'agent_stop' THEN data->>'requested'=1
                ELSE 0 END),"),
    ("runtime", "codex_thread codex_reviewer policy_handover_ledger mcp_server inference_trace plan note", "
        conversation_id TEXT AS (parent_id),"),
    ("usage_ledger", "usage", "
        provider_id TEXT AS (data->>'providerId') STORED,
        model_id TEXT AS (data->>'modelId') STORED,
        billed_to TEXT AS (data->>'$.attribution.userId') STORED,"),
    ("model_catalog", "provider model model_policy model_metadata provider_login", "
        owner_id TEXT AS (data->>'ownerId') STORED,"),
    ("targets", "pool machine source repository_binding repository_host_key repository_checkout_history ssh_key_name agent_ssh_host agent_ssh_target", "
        owner_id TEXT AS (data->>'ownerId') STORED,"),
    ("placements", "microvm chat_workspace short_chat_vm_placement short_chat_cleanup vm_cleanup terminal_attachment editor_attachment", "
        member_id TEXT AS (data->>'memberId') STORED,
        account_id TEXT AS (data->>'ownerId') STORED,"),
    ("integrations", "short_chat_email git_account git_login huggingface_login file_share", "
        owner_id TEXT AS (data->>'ownerId') STORED,"),
    ("shared_workspaces", "project project_deletion project_storage project_workspace project_move project_maintenance", "
        owner_id TEXT AS (data->>'ownerId') STORED,
        archived INTEGER AS (coalesce(data->>'archived',0)) STORED,"),
    ("extensions", "", ""),
];

pub mod import;

const UTC: &str =
    "(length(created_at)=35 AND substr(created_at,11,1)=' ' AND substr(created_at,30)='+00:00')";

// Transcript rows never change owner or speaker. A user message is
// immutable at delivery, including when it raced with another insert.
fn save(table: &str) -> String {
    let mut statement=format!("INSERT INTO {table}(kind,id,parent_id,data,created_at)
        VALUES (?,?,?,?,?) ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data,parent_id=excluded.parent_id");
    if table == "transcript" {
        statement.push_str(
            " WHERE excluded.kind<>'message' OR (
            transcript.parent_id=excluded.parent_id AND transcript.role IS excluded.role
            AND excluded.role IS NOT 'user')",
        );
    }
    statement
}

pub fn schema() -> Value {
    let mut tables = Vec::new();
    let mut routes = BTreeMap::new();
    for &(table, names, _) in DOMAINS {
        tables.push(table);
        for kind in names.split_ascii_whitespace() {
            assert!(routes.insert(kind, table).is_none());
        }
    }
    let transcript = include_str!("transcript.sql")
        .replace("@utc@", UTC)
        .replace(
            "@wanted@",
            "(:prompts=0 OR (role='user' AND trim(data->>'content',char(9,10,13,32))<>''))",
        );
    let ssh = include_str!("key_usage.sql");
    let catalog = |query: &str| format!("{}\n{query}", include_str!("catalog.sql"));
    let restricted = |requested: &str, query: &str| {
        catalog(&format!(
            ", requested(provider_id,model_id,position,choice) AS MATERIALIZED ({requested})\n{}\n{query}",
            include_str!("restrictions.sql")
        ))
    };
    let choice = include_str!("choice.sql");
    let releases = restricted(
        "SELECT value->>'providerId',value->>'modelId',key,value FROM json_each(?1)",
        choice,
    );
    json!({
        "keyUsage": format!("{ssh} SELECT key_id,uses FROM usage"),
        "keyList": format!("{ssh}
            SELECT k.id,k.x509_data,k.purpose,k.purpose_id,coalesce(l.data->>'name',''),coalesce(u.uses,'[]')
            FROM private_ssh_keys k LEFT JOIN personal_ssh_keys p ON p.key_id=k.id
            LEFT JOIN targets l ON l.kind='ssh_key_name' AND l.id=CAST(k.id AS TEXT)
            LEFT JOIN usage u ON u.key_id=k.id
            WHERE ?1 IS NULL OR coalesce(p.owner_id,'')=?1 ORDER BY k.id"),
        "usage":crate::usage::queries(),
        "seed":include_str!("seed.sql"), "transcript":transcript,
        "toolCommand":include_str!("tool_command.sql"),
        "publishModels":"INSERT INTO discovered_models(provider_id,model_id,data)
            SELECT ?1,value->>'id',value FROM json_each(?2) WHERE true
            ON CONFLICT(provider_id,model_id) DO UPDATE SET data=excluded.data",
        "catalogReady":"UPDATE model_catalog SET data=json_set(data,'$.catalogStatus','ready','$.catalogError','',
            '$.modelCount',(SELECT count(*) FROM discovered_models WHERE provider_id=?1))
            WHERE kind='provider' AND id=?1",
        "estimate":"INSERT INTO model_estimates(provider_id,model_id,data)
            SELECT provider_id,model_id,?3 FROM discovered_models WHERE provider_id=?1 AND model_id=?2
            ON CONFLICT(provider_id,model_id) DO UPDATE SET data=excluded.data",
        "choice":restricted("VALUES(?1,?3,0,NULL)",choice),
        "releases":format!("SELECT json_group_array(json(checked)) FROM ({releases})"),
        "searchModels":restricted("VALUES(?1,NULL,0,NULL)",include_str!("search_models.sql")),
        "modelProviders":include_str!("model_providers.sql"),
        "describeModels":catalog(include_str!("describe_models.sql")),
        "checkModels":catalog(include_str!("check_models.sql")),
        "memoryReceipt":include_str!("memory_receipt.sql"),
        "conversation":crate::conversations::queries(),
        "account":accounts::queries(),
        "writes":tables.iter().map(|t|(*t,save(t))).collect::<BTreeMap<_,_>>(),
        "tables":tables, "routes":routes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_known_types_have_sql_routes() {
        let plan = schema();
        assert_eq!(plan["routes"]["agent"], "conversations");
        assert_eq!(plan["routes"]["message"], "transcript");
        assert_eq!(plan["routes"]["agent_input"], "work_queue");
        assert!(plan["routes"]["unrecognized"].is_null());
        for table in plan["routes"].as_object().unwrap().values() {
            assert!(plan["tables"].as_array().unwrap().contains(table));
        }
    }
}
