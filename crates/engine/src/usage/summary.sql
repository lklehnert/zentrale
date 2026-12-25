SELECT json_object(
    'inputTokens', coalesce(sum((data->>'inputTokens')),0),
    'outputTokens', coalesce(sum((data->>'outputTokens')),0),
    'cachedTokens', coalesce(sum((data->>'cachedTokens')),0),
    'cacheInputTokens', coalesce(sum((data->>'inputTokens')) FILTER (WHERE (data->>'tokensKnown') AND (data->>'cacheReadKnown')),0),
    'cacheReadTokens', coalesce(sum((data->>'cachedTokens')) FILTER (WHERE (data->>'tokensKnown') AND (data->>'cacheReadKnown')),0),
    'cacheWriteTokens', coalesce(sum((data->>'cacheWriteTokens')),0),
    'unknownTokenCounts', count(*) FILTER (WHERE NOT coalesce((data->>'tokensKnown'),false)),
    'unknownCacheWrites', count(*) FILTER (WHERE NOT coalesce((data->>'cacheWriteKnown'),false)),
    'realCost', coalesce(sum((data->>'realCost')),0),
    'fictionalCost', coalesce(sum((data->>'fictionalCost')),0),
    'estimated', json(iif(max(data->>'estimated'),'true','false')),
    'unknownPrices', count(*) FILTER (WHERE NOT coalesce((data->>'costKnown'),false)),
    'requestCount', count(*)
)
FROM usage_ledger WHERE kind='usage' AND parent_id=?
