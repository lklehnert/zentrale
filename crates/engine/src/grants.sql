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

-- A shared filesystem and its related conversations have one invitation
-- list. Changes to ordinary workspace metadata cannot alter these rows.
CREATE TABLE IF NOT EXISTS conversation_recipients (
    group_id TEXT NOT NULL CHECK(group_id<>''),
    user_id TEXT NOT NULL CHECK(user_id<>''),
    permission TEXT NOT NULL CHECK(permission IN ('reader','editor')),
    PRIMARY KEY(group_id,user_id)
) STRICT, WITHOUT ROWID;

CREATE VIEW IF NOT EXISTS workspace_access AS
SELECT id AS group_id,kind,coalesce(nullif(owner_id,''),'initial-admin') AS user_id,
    'owner' AS permission FROM shared_workspaces WHERE kind IN ('project','project_deletion')
UNION ALL
SELECT r.group_id,p.kind,r.user_id,r.permission
FROM conversation_recipients r JOIN shared_workspaces p ON p.id=r.group_id
WHERE p.kind IN ('project','project_deletion') AND r.user_id<>coalesce(nullif(p.owner_id,''),'initial-admin');

CREATE VIEW IF NOT EXISTS grant_inputs AS
SELECT id AS conversation_id,'' AS origin,owner_id AS user_id,'owner' AS permission
FROM conversations WHERE kind='agent' AND valid_owner=1 AND parent_id=''
UNION ALL
SELECT a.id,a.parent_id,g.user_id,g.permission
FROM conversations a JOIN workspace_access g ON g.kind='project' AND g.group_id=a.parent_id
WHERE a.kind='agent' AND a.valid_owner=1 AND a.parent_id<>'';

CREATE TRIGGER IF NOT EXISTS grant_invite AFTER INSERT ON conversation_recipients BEGIN
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM grant_inputs
    WHERE origin=new.group_id AND user_id=new.user_id AND permission<>'owner';
END;
CREATE TRIGGER IF NOT EXISTS grant_role AFTER UPDATE OF permission ON conversation_recipients BEGIN
    UPDATE conversation_grants SET permission=new.permission WHERE user_id=new.user_id AND permission<>'owner'
    AND conversation_id IN (SELECT id FROM conversations WHERE kind='agent' AND parent_id=new.group_id);
END;
CREATE TRIGGER IF NOT EXISTS grant_revoke AFTER DELETE ON conversation_recipients BEGIN
    DELETE FROM conversation_grants WHERE user_id=old.user_id AND permission<>'owner'
    AND conversation_id IN (SELECT id FROM conversations WHERE kind='agent' AND parent_id=old.group_id);
END;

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
    (old.kind<>new.kind OR old.id<>new.id OR old.owner_id IS NOT new.owner_id)
BEGIN
    DELETE FROM conversation_grants WHERE old.kind='project' AND old.id<>'' AND conversation_id IN
        (SELECT id FROM conversations WHERE kind='agent' AND parent_id=old.id);
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM grant_inputs WHERE origin=new.id AND new.kind='project' AND new.id<>'';
END;
CREATE TRIGGER IF NOT EXISTS grant_group_delete AFTER DELETE ON shared_workspaces
WHEN old.kind IN ('project','project_deletion') AND old.id<>''
BEGIN
    DELETE FROM conversation_recipients WHERE group_id=old.id;
    DELETE FROM conversation_grants WHERE conversation_id IN
        (SELECT id FROM conversations WHERE kind='agent' AND parent_id=old.id);
END;
