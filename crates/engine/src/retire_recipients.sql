-- Archive old invitations once. They may disagree with later individual
-- revocations. Keep only pending invitations and a suspended owner's role.
INSERT INTO imported_settings(name,value)
SELECT 'historical-recipients',json_group_array(json_array(group_id,user_id,permission))
FROM conversation_recipients HAVING count(*)>0;
DELETE FROM conversation_recipients AS r
WHERE EXISTS (SELECT 1 FROM conversations a WHERE a.kind='agent' AND a.parent_id=r.group_id)
  AND EXISTS (SELECT 1 FROM shared_workspaces p WHERE p.kind='project' AND p.id=r.group_id
      AND r.user_id<>coalesce(nullif(p.owner_id,''),'initial-admin'));
