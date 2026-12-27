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

CREATE VIEW IF NOT EXISTS workspace_owners AS
SELECT id AS group_id,kind,coalesce(nullif(owner_id,''),'initial-admin') AS user_id,
    'owner' AS permission FROM shared_workspaces WHERE kind IN ('project','project_deletion');

-- Count every conversation, including corrupt rows. A grant on just
-- some chats must be visible to the owner, but cannot open a shared disk.
CREATE VIEW IF NOT EXISTS grant_coverage AS
SELECT a.parent_id AS group_id,g.user_id,
       CASE WHEN min(g.permission='owner') THEN 'owner'
            WHEN max(g.permission='reader') THEN 'reader' ELSE 'editor' END AS permission,
       (SELECT count(*) FROM conversations b WHERE b.kind='agent' AND b.parent_id=a.parent_id)-count(*) AS missing,
       min(g.permission)<>max(g.permission) AS mixed
FROM conversations a JOIN conversation_grants g ON g.conversation_id=a.id
WHERE a.kind='agent' AND a.valid_owner=1 AND a.parent_id<>''
GROUP BY a.parent_id,g.user_id;

CREATE VIEW IF NOT EXISTS workspace_access AS
SELECT group_id,'project' AS kind,user_id,permission FROM grant_coverage WHERE missing=0
UNION ALL
SELECT * FROM workspace_owners d WHERE d.kind='project_deletion' OR NOT EXISTS (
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

CREATE VIEW IF NOT EXISTS conversation_owners AS
SELECT id AS conversation_id,'' AS origin,owner_id AS user_id,'owner' AS permission
FROM conversations WHERE kind='agent' AND valid_owner=1 AND parent_id=''
UNION ALL
SELECT a.id,g.group_id,g.user_id,g.permission
FROM conversations a JOIN workspace_owners g ON g.kind='project' AND g.group_id=a.parent_id
WHERE a.kind='agent' AND a.valid_owner=1 AND a.parent_id<>'';

-- A transcript can be shared by itself. Any change spanning a shared disk
-- requires an explicit request and ownership of every affected chat.
CREATE VIEW IF NOT EXISTS conversation_shares AS
SELECT a.id AS chat, a.user_id AS owner, g.user_id AS recipient,
       coalesce(r.permission,'') AS permission, g.missing>0 OR g.mixed AS partial, 0 AS related
FROM authorized_conversations a JOIN grant_coverage g ON g.group_id=a.parent_id
LEFT JOIN conversation_grants r ON r.conversation_id=a.id AND r.user_id=g.user_id
WHERE a.parent_id<>'' AND a.shared_permission='owner' AND g.permission<>'owner';

CREATE TRIGGER IF NOT EXISTS grant_invite INSTEAD OF INSERT ON conversation_shares BEGIN
    SELECT CASE WHEN new.permission NOT IN ('','reader','editor')
        OR (new.permission='editor' AND NOT new.related) OR new.owner=new.recipient
        THEN raise(ABORT,'invalid conversation role') END;
    SELECT CASE WHEN NOT EXISTS (
        SELECT 1 FROM authorized_conversations WHERE id=new.chat AND user_id=new.owner
        AND parent_id<>'' AND permission='owner'
        AND (NOT new.related OR shared_permission='owner')
        AND (new.permission='' OR NOT coalesce(workspace->>'archived',0))
    ) THEN raise(ABORT,'conversation owner required') END;

    DELETE FROM conversation_grants WHERE permission<>'owner' AND user_id=new.recipient AND
        (conversation_id=new.chat OR (new.related AND conversation_id IN (
            SELECT id FROM conversations WHERE kind='agent' AND parent_id=(
                SELECT parent_id FROM conversations WHERE kind='agent' AND id=new.chat))));
    INSERT INTO conversation_grants
        SELECT id,new.recipient,new.permission FROM conversations
        WHERE new.permission<>'' AND kind='agent' AND valid_owner=1 AND (new.related OR id=new.chat)
          AND parent_id=(SELECT parent_id FROM conversations WHERE kind='agent' AND id=new.chat);
END;

-- Restrict both the conversation and the group in each trigger. This
-- lets SQLite look up the relevant grants before grouping them.
-- The new chat has no grants yet. Exactly one missing chat therefore means
-- the account can edit every sibling. Read-only transcripts never enroll
-- their readers in another chat, even if they were the only chat on disk.
CREATE VIEW IF NOT EXISTS initial_grants AS
SELECT * FROM conversation_owners
UNION ALL
SELECT a.id,g.group_id,g.user_id,g.permission
FROM conversations a JOIN grant_coverage g ON g.group_id=a.parent_id
WHERE a.kind='agent' AND a.valid_owner=1 AND g.missing=1 AND g.permission='editor';

CREATE TRIGGER IF NOT EXISTS grant_chat_insert AFTER INSERT ON conversations
WHEN new.kind='agent'
BEGIN
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM initial_grants WHERE conversation_id=new.id AND origin=new.parent_id;
END;
CREATE TRIGGER IF NOT EXISTS grant_chat_update AFTER UPDATE ON conversations
WHEN (old.kind='agent' OR new.kind='agent') AND
    (old.parent_id<>new.parent_id OR old.kind<>new.kind OR old.valid_owner IS NOT new.valid_owner OR
     old.owner_id IS NOT new.owner_id OR old.id<>new.id)
BEGIN
    DELETE FROM conversation_grants WHERE conversation_id=old.id AND old.kind='agent';
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM initial_grants WHERE conversation_id=new.id AND origin=new.parent_id AND new.kind='agent';
END;
CREATE TRIGGER IF NOT EXISTS grant_chat_delete AFTER DELETE ON conversations
WHEN old.kind='agent'
BEGIN
    DELETE FROM conversation_grants WHERE conversation_id=old.id;
END;
CREATE TRIGGER IF NOT EXISTS grant_group_insert AFTER INSERT ON shared_workspaces
WHEN new.kind='project' AND new.id<>''
BEGIN
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM conversation_owners WHERE origin=new.id;
END;
CREATE TRIGGER IF NOT EXISTS grant_group_update AFTER UPDATE ON shared_workspaces
WHEN (old.kind='project' OR new.kind='project') AND (old.kind<>new.kind OR old.id<>new.id)
BEGIN
    DELETE FROM conversation_grants WHERE old.kind='project' AND old.id<>'' AND conversation_id IN
        (SELECT id FROM conversations WHERE kind='agent' AND parent_id=old.id);
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM conversation_owners WHERE origin=new.id AND new.kind='project' AND new.id<>'';
END;
-- Transfer only the two owners. A previous role never returns on transfer.
CREATE TRIGGER IF NOT EXISTS grant_transfer AFTER UPDATE ON shared_workspaces
WHEN old.kind='project' AND new.kind='project' AND old.id=new.id AND new.id<>''
    AND coalesce(nullif(old.owner_id,''),'initial-admin')<>coalesce(nullif(new.owner_id,''),'initial-admin')
BEGIN
    DELETE FROM conversation_grants
    WHERE user_id IN (coalesce(nullif(old.owner_id,''),'initial-admin'),coalesce(nullif(new.owner_id,''),'initial-admin'))
      AND conversation_id IN (SELECT id FROM conversations WHERE kind='agent' AND parent_id=new.id);
    INSERT INTO conversation_grants SELECT conversation_id,user_id,permission FROM conversation_owners
    WHERE origin=new.id;
END;
CREATE TRIGGER IF NOT EXISTS grant_group_delete AFTER DELETE ON shared_workspaces
WHEN old.kind IN ('project','project_deletion') AND old.id<>''
BEGIN
    DELETE FROM conversation_grants WHERE conversation_id IN
        (SELECT id FROM conversations WHERE kind='agent' AND parent_id=old.id);
END;
