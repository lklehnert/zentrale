-- Only live account/target pairs can receive access. Preserve stale settings
-- in full so they can be inspected without regranting a future machine.
INSERT INTO imported_settings SELECT name,value FROM settings
    WHERE name IN ('model_presets:chat','model_presets:project') OR name GLOB 'project_targets:*';
DELETE FROM settings WHERE name IN ('model_presets:chat','model_presets:project') OR name GLOB 'project_targets:*';

INSERT INTO target_grants(user_id,kind,target_id)
    SELECT DISTINCT u.id,t.kind,t.id
    FROM imported_settings AS s
    JOIN users u ON s.name='project_targets:'||u.id
    JOIN json_each(s.value) AS grant
    JOIN execution_targets t ON t.kind=substr(grant.value,1,instr(grant.value,':')-1)
        AND t.id=substr(grant.value,instr(grant.value,':')+1)
    WHERE json_type(s.value)='array' AND grant.type='text' AND coalesce(t.owner_id,'')='';
