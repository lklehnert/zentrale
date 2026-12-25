-- The composite resource key is an index hint, never proof of ownership.
-- A colon can be part of either ID. Old catalogs only set the parent.
WITH catalog AS NOT MATERIALIZED (
    SELECT id, parent_id, data, data->>'id' AS model_id,
           coalesce(nullif(data->>'providerId',''),parent_id) AS provider_id
    FROM model_catalog
    WHERE kind='model' AND json_type(data,'$.id')='text' AND model_id<>''
      AND provider_id<>'' AND parent_id IN ('',provider_id) AND id=provider_id||':'||model_id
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
