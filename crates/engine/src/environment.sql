-- A legacy editor, terminal or download can reach the entire shared
-- filesystem. A single chat grant cannot authorize the other conversations.
SELECT g.permission,coalesce(p.data->>'archived',0)
FROM workspace_access g JOIN shared_workspaces p ON p.kind=g.kind AND p.id=g.group_id
WHERE g.kind='project' AND g.user_id=?1 AND g.group_id=?2 AND g.group_id<>''
  AND (?3='' OR EXISTS (
      SELECT 1 FROM conversations WHERE kind='agent' AND id=?3
          AND parent_id=?2 AND valid_owner=1 AND coalesce(role,'')<>'approver'))
  AND NOT EXISTS (
      SELECT 1 FROM conversations a
      LEFT JOIN conversation_grants r ON r.conversation_id=a.id AND r.user_id=?1
      WHERE a.kind='agent' AND a.parent_id=?2
        AND (a.valid_owner IS NOT 1 OR r.permission IS NULL OR r.permission='reader' AND g.permission<>'reader'))
