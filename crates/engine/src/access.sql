-- Authorize the requested operation in one snapshot. A prompt can run
-- tools on the shared disk. A live diff can read files from every chat.
-- Ordinary transcript reads need only the selected grant.
SELECT a.parent_id,CASE WHEN ?3 THEN a.shared_permission ELSE a.permission END,
       coalesce(a.workspace->>'archived',0)
FROM authorized_conversations a WHERE a.id=?2 AND a.user_id=?1
