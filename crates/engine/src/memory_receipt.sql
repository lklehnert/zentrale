SELECT r.data->>'text'
FROM work_queue r JOIN conversations c ON c.id=r.parent_id AND c.kind='agent'
WHERE r.kind='agent_input' AND r.id=?1 AND r.parent_id=?2
  AND c.valid_owner=1 AND c.owner_id=?3 AND c.parent_id=''
  AND r.state='active' AND r.data->>'agentId'=r.parent_id AND r.data->>'id'=r.id
  AND coalesce(r.data->>'continuation',0)=0 AND json_type(r.data,'$.text')='text'
