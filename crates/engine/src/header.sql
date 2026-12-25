-- An individual read remains possible even if the caller cannot touch
-- the shared environment. Return the permission the composer can use.
SELECT json_remove(a.data,'$.summary'),
        coalesce(a.shared_permission,'reader'),
        coalesce(a.workspace->>'archived',0),coalesce(a.workspace->>'name',''),coalesce(a.workspace->>'directory',''),
        CASE WHEN ?4 AND a.shared_permission IS NOT NULL THEN a.workspace END
    FROM authorized_conversations a WHERE a.user_id=?1 AND a.id=coalesce(nullif(?2,''),(
        SELECT c.id FROM conversations c INDEXED BY conversation_main
        JOIN conversation_grants r ON r.conversation_id=c.id AND r.user_id=?1
        WHERE c.kind='agent' AND c.valid_owner=1 AND c.parent_id=?3 AND c.role='main'
        ORDER BY c.created_at,c.id LIMIT 1))
    AND (?3='' OR a.parent_id=?3)
