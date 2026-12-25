//! A single account-scoped source for navigation, search and paging.
use serde_json::{json, Value};

fn directory(sidebar: bool) -> String {
    // Keep the main-role predicate visible to the partial index. Search also
    // includes delegated conversations and must not inherit the sidebar cap.
    let (filter, rank, page) = if sidebar {
        (
            " AND role='main'",
            ",row_number() OVER (PARTITION BY pinned ORDER BY touched DESC,id DESC) AS position",
            " WHERE position<=100",
        )
    } else {
        ("", "", "")
    };
    format!("WITH allowed AS MATERIALIZED (
        SELECT id,title,parent_id,coalesce(workspace->>'name','') AS project_name,
               touched,state,role,pinned,named{rank}
        FROM authorized_conversations WHERE user_id=?1{filter})
        SELECT json_object('id',id,'name',coalesce(title,''),'projectId',parent_id,'projectName',project_name,
            'role',coalesce(role,''),'status',coalesce(state,''),'chatNamed',json(iif(named=1,'true','false')),
            'chatPinned',json(iif(pinned=1,'true','false')))
        FROM allowed{page} ORDER BY pinned DESC,touched DESC,id DESC")
}

pub fn queries() -> Value {
    let list = |order: &str| {
        format!(
            "SELECT @fields@ FROM authorized_conversations
        WHERE user_id=? AND parent_id=? AND (? IS NULL OR pinned=?) {order} LIMIT ? OFFSET ?"
        )
    };
    json!({
        "create": include_str!("create_conversation.sql"),
        "access": include_str!("access.sql"),
        "header": include_str!("header.sql"),
        "environment": include_str!("environment.sql"),
        "exportThreads": include_str!("export_threads.sql"),
        "directory": directory(false),
        "sidebar": directory(true),
        "byUser": list("AND permission='owner' ORDER BY touched DESC,id DESC"),
        "byWorkspace": list("ORDER BY created_at,id"),
        "workspace": "SELECT p.data,g.permission,p.kind='project_deletion'
            FROM workspace_access g JOIN shared_workspaces p ON p.kind=g.kind AND p.id=g.group_id
            WHERE g.user_id=? AND p.id=? AND (p.kind='project' OR ?) ORDER BY p.kind LIMIT 1",
        "hasRecipients": "SELECT EXISTS(SELECT 1 FROM conversations a
            JOIN conversation_grants g ON g.conversation_id=a.id
            WHERE a.kind='agent' AND a.parent_id=?1 AND g.permission<>'owner' AND (g.permission='editor' OR NOT ?2))",
        "recipients": "SELECT json_object('name',u.name,'username',u.username,
            'permission',s.permission,'partial',json(iif(s.partial,'true','false')))
            FROM conversation_shares s JOIN users u ON u.id=s.recipient
            WHERE s.chat=? AND s.owner=? ORDER BY u.username",
        "share": "INSERT INTO conversation_shares(chat,owner,recipient,permission,related)
            VALUES (?,?,?,?,?)",
        "owned": "SELECT data FROM authorized_conversations
            WHERE id=? AND user_id=? AND parent_id='' AND permission='owner' AND owner_id=user_id",
        "activity": "SELECT json_object('id',id,'projectId',parent_id,'status',state)
            FROM authorized_conversations WHERE user_id=? AND parent_id<>'' AND state IN ('running','interrupted')
            AND coalesce(workspace->>'archived',0)=0",
        "vmExpired": "WITH holders(pinned) AS (
                SELECT a.pinned FROM conversations a
                WHERE a.kind='agent' AND a.parent_id='' AND a.role='main'
                    AND a.owner_id=?1
                UNION ALL
                SELECT a.pinned FROM placements w
                JOIN conversations a ON a.kind='agent' AND a.id=w.parent_id
                WHERE w.kind='chat_workspace' AND w.account_id=?1
            )
            SELECT EXISTS(SELECT 1 FROM placements vm WHERE vm.kind='short_chat_vm_placement' AND vm.id=?1
                AND NOT EXISTS(SELECT 1 FROM holders WHERE pinned=1 OR vm.created_at>?2))",
        "retire": "DELETE FROM placements WHERE member_id=?2 AND (
            (kind='short_chat_vm_placement' AND id=?1) OR
            (kind IN ('short_chat_cleanup','chat_workspace') AND account_id=?1))",
        "hosts": "SELECT DISTINCT member_id FROM placements
            WHERE kind IN ('short_chat_vm_placement','short_chat_cleanup','chat_workspace')
            AND coalesce(member_id,'')<>''",
        "owners": "SELECT id FROM placements WHERE kind='short_chat_vm_placement' ORDER BY id",
        "expired": "SELECT json_object('id',a.id,'owner',a.owner_id) FROM conversations AS a
            WHERE a.kind='agent' AND a.parent_id='' AND a.id>?1
            AND a.valid_owner=1
            AND a.data->>'providerId'='native' AND a.data->>'nativeEndpoint' IS NOT NULL
            AND a.pinned=0 AND a.created_at<=?2
            AND coalesce(julianday(json_extract(a.data,'$.chatUnpinnedAt')),0)<=julianday(?3)
            AND NOT EXISTS (
                SELECT 1 FROM work_queue WHERE kind='agent_input' AND parent_id=a.id AND created_at>?2
                UNION ALL
                SELECT 1 FROM transcript WHERE kind='message' AND parent_id=a.id AND role='user' AND created_at>?2
            )
            ORDER BY a.id
            LIMIT ?4",
        "hasModel": "SELECT EXISTS (SELECT 1 FROM conversations WHERE kind='agent' AND valid_owner=1 AND parent_id=?1
            AND data->>'providerId'=?2 AND (?3='' OR data->>'modelId'=?3))",
        "pendingCleanup": "SELECT data FROM placements WHERE kind=? AND kind IN ('short_chat_cleanup','vm_cleanup')
            AND (data->>'retryAt' IS NULL OR julianday(data->>'retryAt')<=julianday('now'))
            ORDER BY created_at,id LIMIT 100",
        "workspaces": "SELECT json_set(@fields@,'$.permission',g.permission) FROM shared_workspaces p
            JOIN workspace_access g ON g.group_id=p.id AND g.kind=p.kind
            WHERE g.user_id=? ORDER BY p.created_at,p.id LIMIT ? OFFSET ?",
    })
}
