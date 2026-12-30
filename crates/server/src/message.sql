-- Project only what the chat and offline viewer render. The page has
-- already been bounded by indexed cursor seeks in transcript.sql.
json_object(
    'id', r.id, 'role', r.role, 'content', data->>'content',
    'modelName', CASE WHEN r.role='assistant' AND json_type(data,'$.modelName')='text'
                     THEN data->>'modelName' END,
    'providerBrand', CASE WHEN r.role='assistant' THEN coalesce(data->>'providerBrand', (
        SELECT coalesce(p.data->>'brand', CASE
            WHEN p.data->>'authMode'='chatgpt' OR p.data->>'name'='OpenAI' THEN 'openai'
            WHEN p.data->>'kind'<>'openai' THEN p.data->>'kind' END)
        FROM usage_ledger u JOIN model_catalog p ON p.kind='provider' AND p.id=u.data->>'providerId'
        WHERE u.kind='usage' AND u.id=r.id AND u.parent_id=r.parent_id AND u.data->>'purpose'='chat'
    )) END,
    'createdAt', coalesce(data->>'createdAt', r.created_at),
    'durationMillis', CASE WHEN r.role='assistant' AND json_type(data,'$.durationMillis')='integer'
                            AND data->>'durationMillis'>=0 THEN data->>'durationMillis' END,
    'callId', data->>'callId', 'toolName', data->>'toolName',
    'toolCommand', coalesce(data->>'toolCommand', @command@), 'attachments', data->'attachments',
    'activities', json(coalesce((
        SELECT t.data->'activities' FROM transcript t
        WHERE t.kind='tool_activity' AND t.id=r.id AND t.parent_id=r.parent_id
          AND coalesce(nullif(t.data->>'agentId',''),t.parent_id)=t.parent_id
    ), data->'activities')),
    'changes', json((
        SELECT json_group_array(json_object(
            'id',c.id,'path',c.data->>'path','kind',c.data->>'kind',
            'patch',c.data->>'patch','notice',c.data->>'notice',
            'added',c.data->>'added','removed',c.data->>'removed',
            'truncated',c.data->'truncated') ORDER BY c.id)
        FROM transcript c INDEXED BY conversation_changes
        WHERE c.kind='file_change' AND c.parent_id=r.parent_id AND c.message_id=r.id
          AND coalesce(nullif(c.data->>'agentId',''),c.parent_id)=c.parent_id
    )))
