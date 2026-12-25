-- Restrict metadata before pagination. A collaborator can select personal
-- providers already used by a conversation on the same shared disk.
SELECT json_object('id',p.id,'kind',p.data->>'kind','name',p.data->>'name',
    'personal',json(iif(coalesce(p.owner_id,'')<>'','true','false')))
FROM model_catalog p
WHERE p.kind='provider' AND p.data->>'id'=p.id
    AND coalesce(p.owner_id,'') IN ('',?1)
    AND (coalesce(p.owner_id,'') IN ('',?2) OR (?3<>'' AND p.id IN (
        SELECT data->>'providerId' FROM authorized_conversations
        WHERE parent_id=?3 AND user_id=?2 AND shared_permission IN ('editor','owner')
          AND EXISTS (SELECT 1 FROM workspace_owners WHERE kind='project' AND group_id=?3 AND user_id=?1)
          AND NOT coalesce(workspace->>'archived',0)
    )))
    AND (json_type(p.data,'$.connected')='true'
        OR (coalesce(p.data->>'authMode','')<>'oauth' AND p.data->>'catalogStatus'='ready'))
    AND json_type(p.data,'$.modelCount') IN ('integer','real') AND p.data->>'modelCount'>0
ORDER BY p.created_at,p.id LIMIT 500
