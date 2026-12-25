-- Resolve the owner at the same instant as the charge. The provider
-- and per-request events never receive the attribution snapshot.
INSERT INTO usage_ledger(kind,id,parent_id,data,created_at)
VALUES ('usage',?1,?2,json_set(?3,'$.attribution',json_object(
    'projectId',?4, 'userId',CASE WHEN ?4='' THEN ?5 ELSE coalesce((
        SELECT coalesce(nullif(owner_id,''),?6) FROM shared_workspaces
        WHERE kind='project' AND id=?4
    ),'') END)),?7)
