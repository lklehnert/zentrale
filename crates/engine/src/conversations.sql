-- One identity for the directory, deep links, configuration and SSH keys.
-- An imported group must exist and agree with both ownership fields. A
-- standalone conversation must be its own root and have exactly one owner.
CREATE VIEW IF NOT EXISTS active_conversations AS
SELECT a.id,a.parent_id,a.data,a.owner_id,a.role,a.state,a.title,a.created_at,
       p.data AS workspace,p.owner_id AS workspace_owner,
       CASE WHEN p.id IS NULL THEN a.pinned ELSE 0 END AS pinned,
       a.named,
       max(
          a.created_at,
          a.updated_at,
          coalesce((SELECT m.created_at FROM transcript AS m
              WHERE m.kind='message' AND m.parent_id=a.id ORDER BY m.created_at DESC LIMIT 1), ''),
          coalesce((SELECT input.created_at FROM work_queue AS input
              WHERE input.kind='agent_input' AND input.parent_id=a.id ORDER BY input.created_at DESC LIMIT 1), '')
       ) AS touched
FROM conversations a LEFT JOIN shared_workspaces p
    ON a.parent_id<>'' AND p.kind='project' AND p.id=a.parent_id
WHERE a.kind='agent' AND a.valid_owner=1 AND (a.parent_id='' OR p.id IS NOT NULL);
