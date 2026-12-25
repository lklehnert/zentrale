-- Read one choice or a full policy and its defaults in the same snapshot.
-- Only the model and public provider attributes leave the database.
SELECT json_object(
       'choice',json(q.choice),'kind',p.data->>'kind','owner',p.owner_id,
       'model',CASE WHEN q.choice IS NULL THEN json(coalesce(m.data,'{}'))
               ELSE json_object('reasoningLevels',m.data->'reasoningLevels') END,
       'denied',CASE
         WHEN q.provider_id IN (SELECT id FROM restriction)
          AND (q.provider_id,q.model_id) NOT IN permitted THEN 'this model is not enabled by an administrator'
         WHEN s.id IS NOT NULL AND r.model_id IS NULL
           THEN 'this model is not enabled for this conversation'
         ELSE ''
       END,
       'unavailable',CASE
         WHEN p.id IS NULL OR p.data->>'id' IS NOT q.provider_id
           THEN 'select an available model provider'
         WHEN (p.data->>'authMode' IN ('device','browser')
              AND coalesce(p.data->>'credential','')='' AND coalesce(json_type(p.data,'$.oauth'),'')<>'object')
           OR (p.data->>'authMode'='oauth' AND coalesce(p.data->>'connected',0)<>1)
           THEN 'sign in to this provider first'
         WHEN m.model_id IS NULL
           THEN 'selected model is not in the provider catalog; refresh available models'
         ELSE ''
       END,
       'initial',r.default_effort,'released',json(iif(r.model_id IS NULL,'false','true'))) AS checked
FROM requested q
LEFT JOIN model_catalog p ON p.kind='provider' AND p.id=q.provider_id
LEFT JOIN catalog m ON m.provider_id=q.provider_id AND m.model_id=q.model_id
LEFT JOIN conversation_policy s ON ?2 AND coalesce(p.owner_id,'')=''
LEFT JOIN released_models r ON s.id IS NOT NULL AND r.provider_id=q.provider_id AND r.model_id=q.model_id
ORDER BY q.position
