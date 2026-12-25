UPDATE usage_ledger AS usage SET parent_id='', data=json_remove(
    json_set(usage.data, '$.attribution', json_object('userId', a.user_id, 'projectId', a.project_id)),
    '$.agentId', '$.traceId')
FROM attributed a WHERE usage.kind='usage' AND usage.id=a.id
