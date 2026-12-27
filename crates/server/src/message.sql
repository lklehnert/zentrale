-- Project only what the chat and offline viewer render. The page has
-- already been bounded by indexed cursor seeks in transcript.sql.
json_object(
    'id', r.id, 'role', r.role, 'content', data->>'content',
    'modelName', CASE WHEN r.role='assistant' AND json_type(data,'$.modelName')='text'
                     THEN data->>'modelName' END,
    'createdAt', coalesce(data->>'createdAt', r.created_at),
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
