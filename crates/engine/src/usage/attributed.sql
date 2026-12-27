-- Snapshots remain authoritative, even with empty IDs. A legacy charge
-- may inherit only an owner we can still establish at the time of the read.
SELECT usage.id, usage.created_at, usage.data,
    CASE
        WHEN json_type(usage.data, '$.attribution') IS NOT NULL THEN coalesce(usage.data->>'$.attribution.userId', '')
        WHEN project.id IS NOT NULL THEN coalesce(nullif(project.data->>'ownerId', ''), :initial_user)
        WHEN coalesce(agent.data->>'projectId', '') = '' THEN coalesce(agent.data->>'chatOwnerId', '')
        ELSE ''
    END AS user_id,
    CASE
        WHEN json_type(usage.data, '$.attribution') IS NOT NULL THEN coalesce(usage.data->>'$.attribution.projectId', '')
        ELSE coalesce(project.id, '')
    END AS project_id
FROM usage_window AS usage
LEFT JOIN conversations AS agent ON agent.kind IN ('agent','agent_deletion','project_deletion_agent') AND agent.id=usage.parent_id
        AND json_type(usage.data, '$.attribution') IS NULL
    LEFT JOIN shared_workspaces AS project ON project.kind IN ('project','project_deletion') AND project.id=(agent.data->>'projectId')
        AND project.data IS NOT 'null'
