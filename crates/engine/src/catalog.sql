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
),
-- A malformed restriction cannot grant access. Hosted endpoints also use
-- these rules, even if they have no discoverable catalog row.
restriction AS (
    SELECT data FROM model_catalog WHERE kind='model_policy' AND id=?1
      AND (json_type(data)<>'object' OR coalesce(json_type(data,'$.restricted'),'false')<>'false')
),
permitted AS (
    SELECT DISTINCT j.value FROM restriction r, json_each(r.data,'$.models') j
    WHERE json_type(r.data,'$.restricted')='true' AND json_type(r.data,'$.models')='array'
      AND j.type='text'
)
