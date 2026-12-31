-- Only charges with a recorded attribution are stable across project transfers
-- and chat deletions. Resolve older entries at report time.
CREATE INDEX IF NOT EXISTS legacy_usage_day ON usage_ledger(created_at)
    WHERE kind='usage' AND json_type(data,'$.attribution') IS NULL;

CREATE TABLE IF NOT EXISTS usage_daily (
    day TEXT NOT NULL, provider_id TEXT NOT NULL, model_id TEXT NOT NULL,
    user_id TEXT NOT NULL, project_id TEXT NOT NULL, purpose TEXT NOT NULL,
    input_tokens INTEGER NOT NULL, cached_tokens INTEGER NOT NULL, uncached_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL, writes INTEGER NOT NULL, long_writes INTEGER NOT NULL,
    real_cost REAL NOT NULL, fictional_cost REAL NOT NULL,
    unknown_prices INTEGER NOT NULL, estimates INTEGER NOT NULL, unknown_tokens INTEGER NOT NULL,
    unknown_reads INTEGER NOT NULL, unknown_writes INTEGER NOT NULL, requests INTEGER NOT NULL,
    PRIMARY KEY(day, provider_id, model_id, user_id, project_id, purpose)
) STRICT, WITHOUT ROWID;

CREATE VIEW IF NOT EXISTS usage_facts AS
    SELECT rowid AS ledger_row, substr(created_at,1,10) AS day,
        coalesce(provider_id,'') AS provider_id, coalesce(model_id,'') AS model_id,
        coalesce(billed_to,'') AS user_id, coalesce(data->>'$.attribution.projectId','') AS project_id,
        coalesce(data->>'purpose','') AS purpose,
        coalesce(CAST(data->>'inputTokens' AS INTEGER),0) AS input_tokens,
        coalesce(CAST(data->>'cachedTokens' AS INTEGER),0) AS cached_tokens,
        coalesce(CAST(data->>'outputTokens' AS INTEGER),0) AS output_tokens,
        coalesce(CAST(data->>'cacheWriteTokens' AS INTEGER),0) AS writes,
        coalesce(CAST(data->>'cacheWriteLongTokens' AS INTEGER),0) AS long_writes,
        iif(data->>'costKnown',coalesce(CAST(data->>'realCost' AS REAL),0),0) AS real_cost,
        iif(data->>'costKnown',coalesce(CAST(data->>'fictionalCost' AS REAL),0),0) AS fictional_cost,
        NOT coalesce(data->>'costKnown',false) AS unknown_prices,
        iif((data->>'costKnown') AND (data->>'estimated'),1,0) AS estimates,
        NOT coalesce(data->>'tokensKnown',false) AS unknown_tokens,
        NOT coalesce(data->>'cacheReadKnown',false) AS unknown_reads,
        NOT coalesce(data->>'cacheWriteKnown',false) AS unknown_writes
    FROM usage_ledger WHERE kind='usage';
