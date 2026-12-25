-- Re-evaluate the exact workspace and principal at publication time. A
-- directory can be transferred or access revoked during a GitHub lookup.
-- This is intentionally insert-only. A collision cannot rewrite a chat.
INSERT INTO conversations(kind,id,parent_id,data,created_at)
SELECT 'agent',?1,?2,?3,?4
FROM users u
WHERE u.id=?5 AND u.disabled=0
  AND ?3->>'id'=?1 AND ?3->>'projectId'=?2
  AND ?3->>'role'='main' AND ?3->>'status'='idle'
  AND CASE WHEN ?2='' THEN ?3->>'chatOwnerId'=u.id AND ?6=u.id
      ELSE ?3->>'chatOwnerId' IS NULL AND EXISTS (
          SELECT 1 FROM workspace_access a
          JOIN shared_workspaces w ON w.kind=a.kind AND w.id=a.group_id
          JOIN workspace_owners o ON o.kind=w.kind AND o.group_id=w.id
          WHERE a.kind='project' AND a.group_id=?2 AND a.user_id=u.id AND o.user_id=?6
            AND a.permission IN ('owner','editor') AND coalesce(w.data->>'archived',0)=0
            AND (o.user_id=u.id OR NOT EXISTS (
                SELECT 1 FROM model_catalog p
                WHERE p.kind='provider' AND p.id=?3->>'providerId' AND coalesce(p.owner_id,'')<>''
            ) OR EXISTS (
                SELECT 1 FROM active_conversations c WHERE c.parent_id=?2
                  AND c.data->>'providerId'=?3->>'providerId' AND c.data->>'modelId'=?3->>'modelId'
            ))
      ) END
RETURNING id
