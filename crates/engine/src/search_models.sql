SELECT m.data FROM catalog m
WHERE m.parent_id=?1 AND m.provider_id=?1
  AND (lower(m.data->>'name') LIKE ?2 OR lower(m.model_id) LIKE ?2)
  AND (NOT EXISTS (SELECT 1 FROM restriction) OR m.model_id IN permitted)
  AND (?3='' OR m.model_id IN (
    SELECT data->>'modelId' FROM conversations
    WHERE kind='agent' AND parent_id=?3 AND data->>'providerId'=?1
  ))
ORDER BY m.data->>'name',m.id LIMIT ?4 OFFSET ?5
