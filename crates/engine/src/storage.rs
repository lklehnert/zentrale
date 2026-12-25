//! The native engine owns the SQLite schema and the mapping from historical
//! document types. Only these static names are ever used as SQL identifiers.
//! The host obtains one plan at startup and executes it in a transaction.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fmt::Write;

const APPLICATION: u32 = u32::from_be_bytes(*b"ZENT");
const VERSION: u32 = 12;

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

// Source order follows foreign keys. Both importers read column names
// from the destination schema and route historical resources by kind.
fn sources() -> Value {
    let mut entries = Vec::new();
    for (name, target, duck) in [
        ("private_ssh_keys", "", true),
        ("known_ssh_keys", "", true),
        ("personal_ssh_keys", "", false),
        ("ssh_key_rotations", "", false),
        ("personal_known_ssh_keys", "", false),
        ("settings", "", true),
        ("credential_records", "", true),
        ("sessions", "legacy_sessions", true),
        ("users", "", false),
        ("user_sessions", "account_sessions", false),
        ("short_chat_memory", "account_memory", false),
        ("attachment_blobs", "attachments", true),
        ("short_chat_documents", "documents", false),
        ("short_chat_reference_sections", "document_search", false),
        ("events", "", true),
        ("resources", "conversations", true),
    ] {
        let target = if target.is_empty() { name } else { target };
        entries.push(json!({"name":name,"target":target,"duck":duck}));
    }
    Value::Array(entries)
}

pub fn schema() -> Value {
    let mut ddl = String::from(include_str!("schema.sql"));
    let mut tables = Vec::new();
    let mut routes = BTreeMap::new();
    for &(table, names, attributes) in DOMAINS {
        tables.push(table);
        for kind in names.split_ascii_whitespace() {
            assert!(routes.insert(kind, table).is_none());
        }
        let allowed = if names.is_empty() {
            String::new()
        } else {
            format!(" CHECK(kind IN ('{}'))", names.replace(' ', "','"))
        };
        write!(ddl, "
    CREATE TABLE IF NOT EXISTS {table} (
        kind TEXT NOT NULL{allowed},
        id TEXT NOT NULL, parent_id TEXT NOT NULL DEFAULT '',
        data TEXT NOT NULL CHECK(json_valid(data)),
        created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f+00:00','now')),
        {attributes}
        PRIMARY KEY(kind,id)
    ) STRICT;
    CREATE INDEX IF NOT EXISTS {table}_page ON {table}(kind,parent_id,created_at,id);
    CREATE INDEX IF NOT EXISTS {table}_parent ON {table}(parent_id);
    CREATE INDEX IF NOT EXISTS {table}_agent ON {table}(json_extract(data,'$.agentId')) WHERE json_extract(data,'$.agentId') IS NOT NULL AND json_extract(data,'$.agentId')<>parent_id;
    CREATE INDEX IF NOT EXISTS {table}_scope ON {table}(json_extract(data,'$.projectId')) WHERE json_extract(data,'$.projectId') IS NOT NULL AND json_extract(data,'$.projectId')<>parent_id;
").unwrap();
    }
    ddl.push_str(include_str!("indexes.sql"));
    // The predicate must be identical for SQLite to select this partial index.
    let utc = "(length(created_at)=35 AND substr(created_at,11,1)=' ' AND substr(created_at,30)='+00:00')";
    writeln!(ddl, "CREATE INDEX IF NOT EXISTS transcript_offsets ON transcript(parent_id,created_at,id) WHERE kind='message' AND NOT {utc};").unwrap();
    let transcript = include_str!("transcript.sql")
        .replace("@utc@", utc)
        .replace(
            "@wanted@",
            "(:prompts=0 OR (role='user' AND trim(data->>'content',char(9,10,13,32))<>''))",
        );
    ddl.push_str(include_str!("conversations.sql"));
    ddl.push_str(include_str!("grants.sql"));
    let defaults = include_str!("import_defaults.sql");
    let mut upgrades = BTreeMap::new();
    let invites = include_str!("import_recipients.sql");
    let retire = include_str!("retire_recipients.sql");
    let models = include_str!("import_models.sql");
    let retire_defaults = "INSERT INTO imported_settings SELECT name,value FROM settings
          WHERE name GLOB 'model_defaults:project:*';
        DELETE FROM settings WHERE name GLOB 'model_defaults:project:*';";
    let assign = "INSERT INTO conversation_grants
        SELECT o.conversation_id,r.user_id,r.permission
        FROM conversation_owners o JOIN conversation_recipients r ON r.group_id=o.origin
        WHERE o.origin<>'' AND r.user_id<>o.user_id;";
    for version in 2..VERSION {
        let mut before = if version < 10 {
            include_str!("upgrade_grants.sql").to_owned()
        } else {
            String::new()
        };
        // From v5 onwards grants are authoritative. Replaying a historical
        // recipient list would silently reverse per-chat revocations.
        let mut after = String::new();
        if version < 5 {
            before.push_str("DROP TABLE IF EXISTS conversation_grants;");
        }
        if version < 6 {
            after.push_str(invites);
        }
        if version < 5 {
            after.push_str("INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM conversation_owners;");
            after.push_str(assign);
        }
        if version < 10 {
            after.push_str(retire);
        }
        if version < 9 {
            after.push_str(&archive_accounts("main"));
            after.push_str("ALTER TABLE users DROP COLUMN can_create_projects;");
        }
        if version < 4 {
            after.push_str(defaults);
        }
        if version < 11 {
            after.push_str(models);
        }
        if version < 12 {
            after.push_str(include_str!("retire_policies.sql"));
            after.push_str(retire_defaults);
        }
        upgrades.insert(version, json!({"before":before,"after":after}));
    }
    upgrades.insert(0, json!({"after":defaults}));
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
        "application":APPLICATION, "version":VERSION, "ddl":ddl, "upgrades":upgrades,
        "sources":sources(), "validate":include_str!("validate.sql"),
        "archiveAccounts":archive_accounts("prior"),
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
        "createConversation":include_str!("create_conversation.sql"),
        "access":include_str!("access.sql"),
        "header":include_str!("header.sql"),
        "environment":include_str!("environment.sql"),
        "exportThreads":include_str!("export_threads.sql"),
        "previousPolicy":"SELECT json_object(
            'shared',EXISTS(SELECT 1 FROM shared_workspaces WHERE kind='project'),
            'chat',(SELECT value FROM imported_settings WHERE name=?1||'model_presets:chat'),
            'project',(SELECT value FROM imported_settings WHERE name=?1||'model_presets:project'),
            'defaults',(SELECT value FROM settings WHERE name='model_defaults'))",
        "importGrants":format!("{invites}{assign}{retire}{}{defaults}{models}{retire_defaults}",include_str!("import_grants.sql")),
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
