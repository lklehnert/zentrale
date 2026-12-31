, scoped AS (
    SELECT * FROM usage_daily
    WHERE day>=:from_day AND day<:to_day AND (:user_filter='' OR user_id=:user_filter)
        AND (:project_filter='' OR project_id=:project_filter)
    UNION ALL
    SELECT f.day, f.provider_id, f.model_id, a.user_id, a.project_id, f.purpose,
        f.input_tokens, f.cached_tokens, max(f.input_tokens-f.cached_tokens,0),
        f.output_tokens, f.writes, f.long_writes, f.real_cost, f.fictional_cost,
        f.unknown_prices, f.estimates, f.unknown_tokens, f.unknown_reads, f.unknown_writes, 1
    FROM attributed a JOIN usage_facts f ON f.ledger_row=a.id
    WHERE (:user_filter='' OR a.user_id=:user_filter) AND (:project_filter='' OR a.project_id=:project_filter)
)
SELECT json_object(
    'day', day, 'providerId', provider_id, 'modelId', model_id,
    'userId', user_id, 'projectId', project_id, 'purpose', purpose,
    'inputTokens', sum(input_tokens), 'cachedTokens', sum(cached_tokens),
    'uncachedTokens', sum(uncached_tokens), 'outputTokens', sum(output_tokens),
    'cacheWriteTokens', sum(writes), 'cacheWriteLongTokens', sum(long_writes),
    'realCost', sum(real_cost), 'fictionalCost', sum(fictional_cost),
    'unknownPrices', sum(unknown_prices), 'estimatedCosts', sum(estimates),
    'unknownTokenCounts', sum(unknown_tokens), 'unknownCacheReads', sum(unknown_reads),
    'unknownCacheWrites', sum(unknown_writes), 'requestCount', sum(requests)
)
FROM scoped GROUP BY day, provider_id, model_id, user_id, project_id, purpose
ORDER BY day DESC, provider_id, model_id, user_id, project_id, purpose
