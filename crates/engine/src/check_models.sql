-- A new allowlist can include previously disabled models.
SELECT (
    SELECT j.value FROM json_each(?2) j
    LEFT JOIN catalog m ON m.provider_id=?1 AND m.model_id=j.value
    WHERE m.model_id IS NULL LIMIT 1
)
FROM model_catalog p WHERE p.kind='provider' AND p.id=?1 AND p.data->>'id'=?1
