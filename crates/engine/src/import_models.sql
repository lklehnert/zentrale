-- The old key joined two unrestricted strings with ':'. Recover each part
-- from its own column. Unassignable records stay intact and are never served.
CREATE TEMP TABLE assigned_models AS
WITH legacy AS (
    SELECT rowid AS source,
        CASE kind WHEN 'model' THEN coalesce(nullif(data->>'providerId',''),parent_id)
                  ELSE parent_id END AS provider_id,
        CASE kind WHEN 'model' THEN data->>'id'
                  ELSE substr(id,length(parent_id)+2) END AS model_id,
        kind,id,parent_id,data,created_at
    FROM model_catalog WHERE kind IN ('model','model_metadata')
)
SELECT * FROM legacy WHERE typeof(provider_id)='text' AND provider_id<>''
    AND typeof(model_id)='text' AND model_id<>'' AND parent_id IN ('',provider_id)
    AND id=provider_id||':'||model_id;
INSERT INTO discovered_models(provider_id,model_id,data,created_at)
    SELECT provider_id,model_id,data,created_at FROM assigned_models WHERE kind='model';
INSERT INTO model_estimates(provider_id,model_id,data,created_at)
    SELECT provider_id,model_id,data,created_at FROM assigned_models WHERE kind='model_metadata';
DELETE FROM model_catalog WHERE rowid IN (SELECT source FROM assigned_models);
DROP TABLE temp.assigned_models;
