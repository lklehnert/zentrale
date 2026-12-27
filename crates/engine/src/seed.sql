-- Resolve the cut-off and dialogue in the same read snapshot. Never
-- transfer provider state, tool replies, paths or account data to a new model.
WITH boundary AS (
    SELECT created_at,id FROM transcript
    WHERE kind='message' AND parent_id=?1 AND id=?2 AND role='user'
), recent AS (
    SELECT id,created_at,role,data FROM transcript
    WHERE kind='message' AND parent_id=?1 AND role IN ('user','assistant')
      AND (coalesce(data->>'content','')<>'' OR json_array_length(data,'$.attachments')>0)
      AND (?2='' OR (created_at,id)<(SELECT created_at,id FROM boundary))
    ORDER BY created_at DESC,id DESC LIMIT 64
)
SELECT json_group_array(json_object(
    'role',role,'content',data->>'content',
    'attachments',json((SELECT json_group_array(json_array(coalesce(a.value->>'name',''),coalesce(a.value->>'id','')))
        FROM json_each(recent.data,'$.attachments') a WHERE a.type='object'))
) ORDER BY created_at,id) FROM recent
HAVING ?2='' OR EXISTS (SELECT 1 FROM boundary);
