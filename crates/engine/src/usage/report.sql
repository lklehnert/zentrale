, scoped AS (
    SELECT substr(created_at, 1, 10) AS day,
        coalesce(data->>'providerId', '') AS provider_id, coalesce(data->>'modelId', '') AS model_id,
        user_id, project_id, coalesce(data->>'purpose', '') AS purpose,
        coalesce(CAST(data->>'inputTokens' AS INTEGER), 0) AS input_tokens,
        coalesce(CAST(data->>'cachedTokens' AS INTEGER), 0) AS cached_tokens,
        data
    FROM attributed WHERE (:user_filter = '' OR user_id = :user_filter)
        AND (:project_filter = '' OR project_id = :project_filter)
)
SELECT day, provider_id, model_id, user_id, project_id, purpose,
    sum(input_tokens), sum(cached_tokens), sum(max(input_tokens-cached_tokens, 0)),
    sum(coalesce(CAST(data->>'outputTokens' AS INTEGER), 0)),
    sum(coalesce(CAST(data->>'cacheWriteTokens' AS INTEGER), 0)),
    sum(coalesce(CAST(data->>'cacheWriteLongTokens' AS INTEGER), 0)),
    coalesce(sum(CAST(data->>'realCost' AS REAL)) FILTER (WHERE data->>'costKnown'), 0),
    coalesce(sum(CAST(data->>'fictionalCost' AS REAL)) FILTER (WHERE data->>'costKnown'), 0),
    count(*) FILTER (WHERE NOT coalesce(data->>'costKnown', false)),
    count(*) FILTER (WHERE (data->>'costKnown') AND (data->>'estimated')),
    count(*) FILTER (WHERE NOT coalesce(data->>'tokensKnown', false)),
    count(*) FILTER (WHERE NOT coalesce(data->>'cacheReadKnown', false)),
    count(*) FILTER (WHERE NOT coalesce(data->>'cacheWriteKnown', false)), count(*)
FROM scoped GROUP BY day, provider_id, model_id, user_id, project_id, purpose
ORDER BY day DESC, provider_id, model_id, user_id, project_id, purpose
