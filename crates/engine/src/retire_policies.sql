-- Preserve the latest rewrite policy independently of any original v1
-- settings. A second migration must never reinstate an earlier release.
INSERT INTO imported_settings(name,value)
    SELECT 'v11:model_presets:'||scope,json_object('defaults',json(defaults),
        'configured',json(CASE configured WHEN 1 THEN 'true' ELSE 'false' END),
        'presets',json((SELECT json_group_array(json_object(
            'providerId',provider_id,'modelId',model_id,'reasoningLevel',default_effort) ORDER BY position)
            FROM model_releases WHERE scope=p.scope)))
    FROM model_policies p;
DROP TABLE model_releases;
DROP TABLE model_policies;
