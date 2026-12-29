//! A single account-scoped source for navigation, search and paging.
use std::sync::LazyLock;

fn directory(sidebar: bool) -> String {
    // Keep the main-role predicate visible to the partial index. Search also
    // includes delegated conversations and must not inherit the sidebar cap.
    let (filter, rank, page) = if sidebar {
        (
            " AND role='main'",
            ",row_number() OVER (PARTITION BY coalesce(data->>'chatPinned',0) ORDER BY touched DESC,id DESC) AS position",
            " WHERE position<=100",
        )
    } else {
        ("", "", "")
    };
    format!("WITH allowed AS MATERIALIZED (
        SELECT id,title,parent_id,coalesce(workspace->>'name','') AS project_name,
               touched,state,role,coalesce(data->>'chatPinned',0) AS pinned,named{rank}
        FROM authorized_conversations WHERE user_id=?1 AND data->>'continuedBy' IS NOT ?1{filter})
        SELECT json_object('id',id,'name',coalesce(title,''),'projectId',parent_id,'projectName',project_name,
            'role',coalesce(role,''),'status',coalesce(state,''),'chatNamed',json(iif(named=1,'true','false')),
            'chatPinned',json(iif(pinned=1,'true','false')))
        FROM allowed{page} ORDER BY pinned DESC,touched DESC,id DESC")
}

pub static DIRECTORY: LazyLock<String> = LazyLock::new(|| directory(false));
pub static SIDEBAR: LazyLock<String> = LazyLock::new(|| directory(true));
pub const HEADER: &str = include_str!("header.sql");
pub const EXPORT_THREADS: &str = include_str!("export_threads.sql");
pub const SEED: &str = include_str!("seed.sql");

pub const RECIPIENTS: &str = "SELECT json_object('name',u.name,'username',u.username,
    'permission',s.permission,'partial',json(iif(s.partial,'true','false')))
    FROM conversation_shares s JOIN users u ON u.id=s.recipient
    WHERE s.chat=? AND s.owner=? ORDER BY u.username";

pub const SHARE: &str = "INSERT INTO conversation_shares(chat,owner,recipient,permission,related)
    VALUES (?,?,?,?,?)";

pub const EXPIRED: &str = "SELECT json_object('id',a.id,'owner',a.owner_id) FROM conversations AS a
    WHERE a.kind='agent' AND a.parent_id='' AND a.id>?1
    AND a.valid_owner=1
    AND length(a.data->>'nativeEndpoint')=64
    AND a.pinned=0 AND a.created_at<=?2
    AND coalesce(julianday(json_extract(a.data,'$.chatUnpinnedAt')),0)<=julianday(?3)
    AND NOT EXISTS (
        SELECT 1 FROM work_queue WHERE kind='agent_input' AND parent_id=a.id AND created_at>?2
        UNION ALL
        SELECT 1 FROM transcript WHERE kind='message' AND parent_id=a.id AND role='user' AND created_at>?2
    )
    ORDER BY a.id
    LIMIT ?4";
