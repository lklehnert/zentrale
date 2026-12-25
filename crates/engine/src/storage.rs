//! The native engine owns the SQLite schema and the mapping from historical
//! document types. Only these static names are ever used as SQL identifiers.

pub mod accounts;
pub mod catalog;
pub mod credentials;
pub mod database;
pub mod inbox;

pub struct Store {
    pub db: rusqlite::Connection,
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

mod import;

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

pub fn transcript(projection: &str) -> String {
    let view = projection.replace("@command@", include_str!("tool_command.sql"));
    include_str!("transcript.sql")
        .replace("@projection@", &view)
        .replace("@utc@", UTC)
        .replace(
            "@wanted@",
            "(:prompts=0 OR (role='user' AND trim(data->>'content',char(9,10,13,32))<>''))",
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_known_types_have_sql_routes() {
        let mut routes = std::collections::BTreeMap::new();
        for &(table, kinds, _) in DOMAINS {
            for kind in kinds.split_ascii_whitespace() {
                assert!(routes.insert(kind, table).is_none());
            }
        }
        assert_eq!(routes["agent"], "conversations");
        assert_eq!(routes["message"], "transcript");
        assert_eq!(routes["agent_input"], "work_queue");
        assert!(!routes.contains_key("unrecognized"));
    }
}
