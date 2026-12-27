-- Keep saved choices visible even after revocation or catalog removal.
SELECT json_set(c.value,
    '$.providerName',p.data->>'name','$.providerKind',p.data->>'kind',
    '$.personal',json(iif(coalesce(p.owner_id,'')<>'','true','false')),
    '$.displayName',m.name,'$.reasoningLevels',m.data->'reasoningLevels',
    '$.contextWindow',CASE WHEN m.data->>'contextWindow'>0 THEN m.data->>'contextWindow' END,
    '$.known',m.model_id IS NOT NULL AND p.id IS NOT NULL)
FROM json_each(?1) c
LEFT JOIN model_catalog p ON p.kind='provider' AND p.id=c.value->>'providerId' AND c.value->>'modelId'<>''
    AND p.data->>'id'=p.id
LEFT JOIN catalog m ON m.provider_id=c.value->>'providerId' AND m.model_id=c.value->>'modelId'
ORDER BY c.key
