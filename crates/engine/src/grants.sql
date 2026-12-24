-- The only authority for chat access. A legacy space is never an access key.
CREATE TABLE IF NOT EXISTS conversation_grants (
    conversation_id TEXT NOT NULL,
    user_id TEXT NOT NULL CHECK(user_id<>''),
    permission TEXT NOT NULL CHECK(permission IN ('owner','reader','editor')),
    PRIMARY KEY(conversation_id,user_id)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX IF NOT EXISTS conversation_owner ON conversation_grants(conversation_id)
    WHERE permission='owner';
CREATE INDEX IF NOT EXISTS account_conversations ON conversation_grants(user_id,conversation_id);

CREATE VIEW IF NOT EXISTS authorized_conversations AS
    SELECT a.*,g.user_id,g.permission FROM active_conversations a
    JOIN conversation_grants g ON g.conversation_id=a.id;

-- Inputs to the migration and the compatibility writer. Old clients can
-- still change the owner and revoke sharing. No access query reads these lists.
CREATE VIEW IF NOT EXISTS grant_inputs AS
SELECT a.id AS conversation_id,a.parent_id AS origin,
    CASE WHEN a.parent_id='' THEN a.owner_id
         ELSE coalesce(nullif(p.owner_id,''),'initial-admin') END AS user_id,
    'owner' AS permission
FROM conversations a LEFT JOIN shared_workspaces p
    ON a.parent_id<>'' AND p.kind='project' AND p.id=a.parent_id
WHERE a.kind='agent' AND a.valid_owner=1 AND (a.parent_id='' OR p.id IS NOT NULL)
UNION ALL
SELECT DISTINCT a.id,a.parent_id,m.value,
    CASE WHEN EXISTS(SELECT 1 FROM json_each(p.data,'$.readOnlyMemberIds') r
                    WHERE r.value=m.value) THEN 'reader' ELSE 'editor' END
FROM conversations a JOIN shared_workspaces p ON p.kind='project' AND p.id=a.parent_id
JOIN json_each(p.data,'$.memberIds') m
WHERE a.kind='agent' AND a.valid_owner=1 AND a.parent_id<>''
    AND json_type(p.data,'$.memberIds')='array'
    AND coalesce(json_type(p.data,'$.readOnlyMemberIds'),'null') IN ('array','null')
    AND m.type='text' AND m.value<>'' AND m.value<>coalesce(nullif(p.owner_id,''),'initial-admin');

CREATE TRIGGER IF NOT EXISTS grant_chat_insert AFTER INSERT ON conversations
WHEN new.kind='agent'
BEGIN
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM grant_inputs WHERE conversation_id=new.id;
END;
CREATE TRIGGER IF NOT EXISTS grant_chat_update AFTER UPDATE ON conversations
WHEN (old.kind='agent' OR new.kind='agent') AND
    (old.parent_id<>new.parent_id OR old.kind<>new.kind OR old.valid_owner IS NOT new.valid_owner OR
     old.owner_id IS NOT new.owner_id OR old.id<>new.id)
BEGIN
    DELETE FROM conversation_grants WHERE conversation_id=old.id AND old.kind='agent';
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM grant_inputs WHERE conversation_id=new.id AND new.kind='agent';
END;
CREATE TRIGGER IF NOT EXISTS grant_chat_delete AFTER DELETE ON conversations
WHEN old.kind='agent'
BEGIN
    DELETE FROM conversation_grants WHERE conversation_id=old.id;
END;
CREATE TRIGGER IF NOT EXISTS grant_group_insert AFTER INSERT ON shared_workspaces
WHEN new.kind='project' AND new.id<>''
BEGIN
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM grant_inputs WHERE origin=new.id;
END;
CREATE TRIGGER IF NOT EXISTS grant_group_update AFTER UPDATE ON shared_workspaces
WHEN (old.kind='project' OR new.kind='project') AND
    (old.kind<>new.kind OR old.id<>new.id OR old.owner_id IS NOT new.owner_id OR
     old.data->'memberIds' IS NOT new.data->'memberIds' OR
     old.data->'readOnlyMemberIds' IS NOT new.data->'readOnlyMemberIds')
BEGIN
    DELETE FROM conversation_grants WHERE old.kind='project' AND old.id<>'' AND conversation_id IN
        (SELECT id FROM conversations WHERE kind='agent' AND parent_id=old.id);
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM grant_inputs WHERE origin=new.id AND new.kind='project' AND new.id<>'';
END;
CREATE TRIGGER IF NOT EXISTS grant_group_delete AFTER DELETE ON shared_workspaces
WHEN old.kind='project' AND old.id<>''
BEGIN
    DELETE FROM conversation_grants WHERE conversation_id IN
        (SELECT id FROM conversations WHERE kind='agent' AND parent_id=old.id);
END;
