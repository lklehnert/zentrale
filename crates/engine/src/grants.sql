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

-- Invitations seed new chats. They do not authorize any populated workspace.
CREATE TABLE IF NOT EXISTS conversation_recipients (
    group_id TEXT NOT NULL CHECK(group_id<>''),
    user_id TEXT NOT NULL CHECK(user_id<>''),
    permission TEXT NOT NULL CHECK(permission IN ('reader','editor')),
    PRIMARY KEY(group_id,user_id)
) STRICT, WITHOUT ROWID;

CREATE VIEW IF NOT EXISTS grant_defaults AS
SELECT id AS group_id,kind,coalesce(nullif(owner_id,''),'initial-admin') AS user_id,
    'owner' AS permission FROM shared_workspaces WHERE kind IN ('project','project_deletion')
UNION ALL
SELECT r.group_id,p.kind,r.user_id,r.permission
FROM conversation_recipients r JOIN shared_workspaces p ON p.id=r.group_id
WHERE p.kind IN ('project','project_deletion') AND r.user_id<>coalesce(nullif(p.owner_id,''),'initial-admin');

-- A shared operation can affect every conversation on disk. A single
-- missing grant removes access. A read-only grant caps the whole operation.
-- Count invalid agents too, so inconsistent ownership fails closed.
CREATE VIEW IF NOT EXISTS workspace_access AS
SELECT a.parent_id AS group_id,'project' AS kind,g.user_id,
       CASE WHEN min(g.permission='owner') THEN 'owner'
            WHEN max(g.permission='reader') THEN 'reader' ELSE 'editor' END AS permission
FROM conversations a JOIN conversation_grants g ON g.conversation_id=a.id
WHERE a.kind='agent' AND a.valid_owner=1 AND a.parent_id<>''
GROUP BY a.parent_id,g.user_id
HAVING count(*)=(SELECT count(*) FROM conversations b WHERE b.kind='agent' AND b.parent_id=a.parent_id)
UNION ALL
SELECT * FROM grant_defaults d WHERE d.kind='project_deletion' OR NOT EXISTS (
    SELECT 1 FROM conversations a WHERE a.kind='agent' AND a.parent_id=d.group_id);

-- Selecting a chat still uses its own grant. Shared permissions are
-- evaluated only for operations which need them, never for a directory.
CREATE VIEW IF NOT EXISTS authorized_conversations AS
SELECT a.*,g.user_id,g.permission,
       CASE WHEN a.parent_id='' THEN g.permission ELSE (
           SELECT permission FROM workspace_access
           WHERE kind='project' AND group_id=a.parent_id AND user_id=g.user_id
       ) END AS shared_permission
FROM active_conversations a JOIN conversation_grants g ON g.conversation_id=a.id;

CREATE VIEW IF NOT EXISTS grant_inputs AS
SELECT id AS conversation_id,'' AS origin,owner_id AS user_id,'owner' AS permission
FROM conversations WHERE kind='agent' AND valid_owner=1 AND parent_id=''
UNION ALL
SELECT a.id,a.parent_id,g.user_id,g.permission
FROM conversations a JOIN grant_defaults g ON g.kind='project' AND g.group_id=a.parent_id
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
WHEN (old.kind='project' OR new.kind='project') AND (old.kind<>new.kind OR old.id<>new.id)
BEGIN
    DELETE FROM conversation_grants WHERE old.kind='project' AND old.id<>'' AND conversation_id IN
        (SELECT id FROM conversations WHERE kind='agent' AND parent_id=old.id);
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM grant_inputs WHERE origin=new.id AND new.kind='project' AND new.id<>'';
END;
-- A transfer affects only the two owners. Never replay other invitations.
CREATE TRIGGER IF NOT EXISTS grant_transfer AFTER UPDATE ON shared_workspaces
WHEN old.kind='project' AND new.kind='project' AND old.id=new.id AND new.id<>''
    AND coalesce(nullif(old.owner_id,''),'initial-admin')<>coalesce(nullif(new.owner_id,''),'initial-admin')
BEGIN
    DELETE FROM conversation_grants
    WHERE user_id IN (coalesce(nullif(old.owner_id,''),'initial-admin'),coalesce(nullif(new.owner_id,''),'initial-admin'))
      AND conversation_id IN (SELECT id FROM conversations WHERE kind='agent' AND parent_id=new.id);
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM grant_inputs
    WHERE origin=new.id AND (permission='owner' OR user_id=coalesce(nullif(old.owner_id,''),'initial-admin'));
END;
CREATE TRIGGER IF NOT EXISTS grant_group_delete AFTER DELETE ON shared_workspaces
WHEN old.kind IN ('project','project_deletion') AND old.id<>''
BEGIN
    DELETE FROM conversation_recipients WHERE group_id=old.id;
    DELETE FROM conversation_grants WHERE conversation_id IN
        (SELECT id FROM conversations WHERE kind='agent' AND parent_id=old.id);
END;
