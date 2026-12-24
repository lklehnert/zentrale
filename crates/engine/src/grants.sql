-- One row per account and conversation. Ownership stays on the conversation.
-- Only this adapter for old shared histories reads membership arrays.
CREATE TABLE IF NOT EXISTS conversation_grants (
    conversation_id TEXT NOT NULL,
    user_id TEXT NOT NULL CHECK(user_id<>''),
    workspace_id TEXT NOT NULL CHECK(workspace_id<>''),
    permission TEXT NOT NULL CHECK(permission IN ('reader','editor')),
    PRIMARY KEY(conversation_id,user_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS grants_workspace ON conversation_grants(workspace_id);

CREATE VIEW IF NOT EXISTS imported_members AS
SELECT DISTINCT a.id AS conversation_id,m.value AS user_id,p.id AS workspace_id,
    CASE WHEN EXISTS(SELECT 1 FROM json_each(p.data,'$.readOnlyMemberIds') r
                    WHERE r.value=m.value) THEN 'reader' ELSE 'editor' END AS permission
FROM conversations a JOIN shared_workspaces p ON p.kind='project' AND p.id=a.parent_id
JOIN json_each(p.data,'$.memberIds') m
WHERE a.kind='agent' AND a.valid_owner=1 AND a.parent_id<>''
    AND json_type(p.data,'$.memberIds')='array'
    AND coalesce(json_type(p.data,'$.readOnlyMemberIds'),'null') IN ('array','null')
    AND m.type='text' AND m.value<>'';

-- New conversations have no workspace. For old clients and imports the
-- two sides may arrive in either order. Never refresh on unrelated writes.
CREATE TRIGGER IF NOT EXISTS grant_chat_insert AFTER INSERT ON conversations
WHEN new.kind='agent' AND new.parent_id<>''
BEGIN
    INSERT INTO conversation_grants SELECT * FROM imported_members WHERE conversation_id=new.id;
END;
CREATE TRIGGER IF NOT EXISTS grant_chat_update AFTER UPDATE ON conversations
WHEN (old.kind='agent' OR new.kind='agent') AND
    (old.parent_id<>new.parent_id OR old.kind<>new.kind OR old.valid_owner IS NOT new.valid_owner OR old.id<>new.id)
BEGIN
    DELETE FROM conversation_grants WHERE conversation_id=old.id AND old.kind='agent';
    INSERT INTO conversation_grants SELECT * FROM imported_members WHERE conversation_id=new.id AND new.kind='agent';
END;
CREATE TRIGGER IF NOT EXISTS grant_chat_delete AFTER DELETE ON conversations
WHEN old.kind='agent' AND old.parent_id<>''
BEGIN
    DELETE FROM conversation_grants WHERE conversation_id=old.id;
END;
CREATE TRIGGER IF NOT EXISTS grant_group_insert AFTER INSERT ON shared_workspaces
WHEN new.kind='project'
BEGIN
    INSERT INTO conversation_grants SELECT * FROM imported_members WHERE workspace_id=new.id;
END;
CREATE TRIGGER IF NOT EXISTS grant_group_update AFTER UPDATE ON shared_workspaces
WHEN (old.kind='project' OR new.kind='project') AND
    (old.kind<>new.kind OR old.id<>new.id OR
     old.data->'memberIds' IS NOT new.data->'memberIds' OR
     old.data->'readOnlyMemberIds' IS NOT new.data->'readOnlyMemberIds')
BEGIN
    DELETE FROM conversation_grants WHERE workspace_id=old.id AND old.kind='project';
    INSERT INTO conversation_grants SELECT * FROM imported_members WHERE workspace_id=new.id AND new.kind='project';
END;
CREATE TRIGGER IF NOT EXISTS grant_group_delete AFTER DELETE ON shared_workspaces
WHEN old.kind='project'
BEGIN
    DELETE FROM conversation_grants WHERE workspace_id=old.id;
END;
