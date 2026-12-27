-- Each lookup uses the exact provider/model pair. Apply only the five
-- editable values, even if an old estimate contains other fields.
WITH catalog AS NOT MATERIALIZED (
    SELECT m.provider_id, m.model_id, m.name, coalesce((
        SELECT json_set(m.data,
            '$.contextWindow',e.data->>'contextWindow',
            '$.inputPrice',e.data->>'inputPrice',
            '$.outputPrice',e.data->>'outputPrice',
            '$.cachedPrice',e.data->>'cachedPrice',
            '$.pricesKnown',e.data->'pricesKnown',
            '$.metadataEstimated',json('true'))
        FROM model_estimates e WHERE (e.provider_id,e.model_id)=(m.provider_id,m.model_id)
    ),m.data) AS data FROM discovered_models m
)
