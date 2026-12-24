-- The previous server persisted three fields for one destination. Accept
-- exactly one of them. A malformed record must never enable another host.
INSERT INTO conversation_defaults(id) VALUES(1) ON CONFLICT(id) DO NOTHING;
UPDATE conversation_defaults SET
    retention=nullif(value->>'retentionDays',0),
    lifetime=nullif(value->>'vmLifetimeDays',0),
    target=CASE
        WHEN json_type(value)<>'object'
          OR json_type(value,'$.retentionDays') NOT IN ('integer','null')
          OR json_type(value,'$.vmLifetimeDays') NOT IN ('integer','null')
          OR json_type(value,'$.local') NOT IN ('true','false','null')
          OR json_type(value,'$.machineId') NOT IN ('text','null')
          OR json_type(value,'$.poolId') NOT IN ('text','null')
          OR coalesce(value->>'local',0)+(coalesce(value->>'machineId','')<>'')+
             (coalesce(value->>'poolId','')<>'')>1 THEN NULL
        WHEN value->>'local' THEN 'local'
        WHEN value->>'machineId'<>'' THEN 'machine:'||(value->>'machineId')
        WHEN value->>'poolId'<>'' THEN 'pool:'||(value->>'poolId')
        ELSE 'disabled' END
FROM settings WHERE name='short_chat_execution' AND value<>'';
INSERT INTO imported_settings SELECT name,value FROM settings WHERE name='short_chat_execution';
DELETE FROM settings WHERE name='short_chat_execution';
