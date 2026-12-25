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
SELECT json_object(
    'day', day,
    'providerId', provider_id,
    'modelId', model_id,
    'userId', user_id,
    'projectId', project_id,
    'purpose', purpose,
    'inputTokens', sum(input_tokens),
    'cachedTokens', sum(cached_tokens),
    'uncachedTokens', sum(max(input_tokens-cached_tokens, 0)),
    'outputTokens', sum(coalesce(CAST(data->>'outputTokens' AS INTEGER), 0)),
    'cacheWriteTokens', sum(coalesce(CAST(data->>'cacheWriteTokens' AS INTEGER), 0)),
    'cacheWriteLongTokens', sum(coalesce(CAST(data->>'cacheWriteLongTokens' AS INTEGER), 0)),
    'realCost', coalesce(sum(CAST(data->>'realCost' AS REAL)) FILTER (WHERE data->>'costKnown'), 0),
    'fictionalCost', coalesce(sum(CAST(data->>'fictionalCost' AS REAL)) FILTER (WHERE data->>'costKnown'), 0),
    'unknownPrices', count(*) FILTER (WHERE NOT coalesce(data->>'costKnown', false)),
    'estimatedCosts', count(*) FILTER (WHERE (data->>'costKnown') AND (data->>'estimated')),
    'unknownTokenCounts', count(*) FILTER (WHERE NOT coalesce(data->>'tokensKnown', false)),
    'unknownCacheReads', count(*) FILTER (WHERE NOT coalesce(data->>'cacheReadKnown', false)),
    'unknownCacheWrites', count(*) FILTER (WHERE NOT coalesce(data->>'cacheWriteKnown', false)),
    'requestCount', count(*)
)
FROM scoped GROUP BY day, provider_id, model_id, user_id, project_id, purpose
ORDER BY day DESC, provider_id, model_id, user_id, project_id, purpose
