-- Project only catalog metadata. Provider credentials and the list of other
-- grants must never cross the storage boundary during model selection.
-- ?1 provider, ?2 model, ?3 release scope (empty for installation services).
SELECT coalesce(p.data->>'kind',''), coalesce(p.owner_id,''),
       coalesce(m.data,'{}'),
       CASE
         WHEN a.id IS NOT NULL AND (
           json_type(a.data) <> 'object'
           OR coalesce(json_type(a.data,'$.restricted'),'false') NOT IN ('true','false')
           OR (a.data->>'restricted' AND NOT EXISTS (
             SELECT 1 FROM json_each(a.data,'$.models')
             WHERE json_type(a.data,'$.models')='array' AND type='text' AND value=?2
           ))
         ) THEN 'this model is not enabled by an administrator'
         WHEN s.configured AND r.model_id IS NULL
           THEN 'this model is not enabled for this conversation'
         ELSE ''
       END,
       CASE
         WHEN p.id IS NULL OR p.data->>'id' IS NOT ?1
           THEN 'select an available model provider'
         WHEN (p.data->>'authMode' IN ('device','browser')
              AND coalesce(p.data->>'credential','')='' AND coalesce(json_type(p.data,'$.oauth'),'')<>'object')
           OR (p.data->>'authMode'='oauth' AND coalesce(p.data->>'connected',0)<>1)
           THEN 'sign in to this provider first'
         WHEN m.id IS NULL
           THEN 'selected model is not in the provider catalog; refresh available models'
         ELSE ''
       END,
       CASE WHEN s.configured THEN r.default_effort END
FROM (SELECT 1)
LEFT JOIN model_catalog p ON p.kind='provider' AND p.id=?1
LEFT JOIN model_catalog m ON m.kind='model' AND m.id=?1||':'||?2
    AND m.data->>'id'=?2
    -- Older catalogs only store the provider in parent_id.
    AND coalesce(nullif(m.data->>'providerId',''),m.parent_id)=?1
    AND m.parent_id IN ('',?1)
LEFT JOIN model_catalog a ON a.kind='model_policy' AND a.id=?1
LEFT JOIN model_policies s ON s.scope=?3 AND coalesce(p.owner_id,'')=''
LEFT JOIN model_releases r ON r.scope=s.scope AND r.provider_id=?1 AND r.model_id=?2
