-- Only the requested accounts may participate in this check. Restrict on
-- both keys even when different accounts advertise the same model name.
, restriction AS (
    SELECT id, data FROM model_catalog WHERE kind='model_policy'
      AND id IN (SELECT provider_id FROM requested)
      AND (json_type(data)<>'object' OR coalesce(json_type(data,'$.restricted'),'false')<>'false')
),
permitted AS (
    SELECT DISTINCT r.id, j.value FROM restriction r, json_each(r.data,'$.models') j
    WHERE json_type(r.data,'$.restricted')='true' AND json_type(r.data,'$.models')='array'
      AND j.type='text'
)
