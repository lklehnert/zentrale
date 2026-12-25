SELECT
        coalesce(sum((data->>'inputTokens')),0),
        coalesce(sum((data->>'outputTokens')),0),
        coalesce(sum((data->>'cachedTokens')),0),
        coalesce(sum((data->>'inputTokens')) FILTER (WHERE (data->>'tokensKnown') AND (data->>'cacheReadKnown')),0),
        coalesce(sum((data->>'cachedTokens')) FILTER (WHERE (data->>'tokensKnown') AND (data->>'cacheReadKnown')),0),
        coalesce(sum((data->>'cacheWriteTokens')),0),
        count(*) FILTER (WHERE NOT coalesce((data->>'tokensKnown'),false)),
        count(*) FILTER (WHERE NOT coalesce((data->>'cacheWriteKnown'),false)),
        coalesce(sum((data->>'realCost')),0),
        coalesce(sum((data->>'fictionalCost')),0),
        coalesce(max((data->>'estimated')),false),
        count(*) FILTER (WHERE NOT coalesce((data->>'costKnown'),false)),
        count(*)
        FROM usage_ledger WHERE kind='usage' AND parent_id=?
