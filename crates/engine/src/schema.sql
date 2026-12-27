CREATE TABLE IF NOT EXISTS private_ssh_keys (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    x509_data BLOB,
    purpose TEXT NOT NULL DEFAULT '',
    purpose_id TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE TABLE IF NOT EXISTS known_ssh_keys (x509_data BLOB PRIMARY KEY) STRICT;
CREATE TABLE IF NOT EXISTS personal_ssh_keys (
    key_id INTEGER PRIMARY KEY REFERENCES private_ssh_keys(id) ON DELETE CASCADE,
    owner_id TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS ssh_key_rotations (
    key_id INTEGER PRIMARY KEY REFERENCES private_ssh_keys(id) ON DELETE CASCADE,
    replacement BLOB NOT NULL,
    old_public TEXT NOT NULL DEFAULT '',
    routes TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE TABLE IF NOT EXISTS personal_known_ssh_keys (
    owner_id TEXT NOT NULL, x509_data BLOB NOT NULL,
    PRIMARY KEY(owner_id,x509_data)
) STRICT;
CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS conversation_defaults (
    id INTEGER PRIMARY KEY CHECK(id=1),
    retention INTEGER CHECK(retention BETWEEN 1 AND 3650),
    lifetime INTEGER CHECK(lifetime BETWEEN 1 AND 3650),
    target TEXT NOT NULL DEFAULT 'disabled' CHECK(
        target IN ('disabled','local') OR
        ((target GLOB 'machine:?*' OR target GLOB 'pool:?*') AND instr(target,'/')=0))
) STRICT;
CREATE VIEW IF NOT EXISTS conversation_settings AS
    SELECT coalesce(retention,45) AS retention_days, coalesce(lifetime,7) AS lifetime_days, target
    FROM conversation_defaults WHERE id=1;

CREATE TABLE IF NOT EXISTS credential_records (name TEXT PRIMARY KEY, ciphertext BLOB NOT NULL) STRICT;
CREATE TABLE IF NOT EXISTS users (
    id TEXT PRIMARY KEY, username TEXT NOT NULL UNIQUE COLLATE NOCASE,
    name TEXT NOT NULL, role TEXT NOT NULL CHECK(role IN ('admin','user')),
    disabled INTEGER NOT NULL DEFAULT 0 CHECK(disabled IN (0,1)), monthly_token_limit INTEGER NOT NULL DEFAULT 0 CHECK(monthly_token_limit >= 0),
    monthly_cost_limit REAL NOT NULL DEFAULT 0 CHECK(monthly_cost_limit >= 0),
    password_hash TEXT NOT NULL DEFAULT '', oidc_issuer TEXT NOT NULL DEFAULT '', oidc_subject TEXT NOT NULL DEFAULT '',
    CHECK((password_hash <> '' AND oidc_issuer = '' AND oidc_subject = '') OR
          (password_hash = '' AND oidc_issuer <> '' AND oidc_subject <> ''))
) STRICT;
CREATE UNIQUE INDEX IF NOT EXISTS users_oidc_identity ON users(oidc_issuer,oidc_subject) WHERE oidc_issuer <> '';
CREATE TABLE IF NOT EXISTS account_sessions (
    token_hash TEXT PRIMARY KEY, user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at TIMESTAMP NOT NULL
);
CREATE INDEX IF NOT EXISTS account_sessions_account ON account_sessions(user_id);
CREATE VIEW IF NOT EXISTS active_sessions AS
    SELECT s.token_hash,u.id,u.username,u.name,u.role,u.disabled,u.monthly_token_limit,u.monthly_cost_limit,u.oidc_issuer
    FROM account_sessions s JOIN users u ON u.id=s.user_id
    WHERE u.disabled=0 AND julianday(s.expires_at)>julianday('now');
CREATE TRIGGER IF NOT EXISTS protect_admin BEFORE UPDATE OF disabled,role ON users
    WHEN old.id='initial-admin' AND (new.disabled OR new.role<>'admin') BEGIN
    SELECT raise(ABORT,'the initial administrator cannot be disabled or demoted');
END;
CREATE TRIGGER IF NOT EXISTS revoke_sessions AFTER UPDATE ON users
    WHEN new.disabled OR new.password_hash<>old.password_hash OR
         new.oidc_issuer<>old.oidc_issuer OR new.oidc_subject<>old.oidc_subject BEGIN
    DELETE FROM account_sessions WHERE user_id=old.id;
END;
CREATE TABLE IF NOT EXISTS account_memory (
    user_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    enabled INTEGER NOT NULL DEFAULT 1,
    revision INTEGER NOT NULL,
    entries TEXT NOT NULL CHECK(json_valid(entries) AND json_type(entries)='array')
) STRICT;
CREATE TABLE IF NOT EXISTS attachments (
    agent_id TEXT NOT NULL, project_id TEXT NOT NULL, id TEXT NOT NULL,
    metadata TEXT NOT NULL CHECK(json_valid(metadata)), bytes BLOB NOT NULL,
    PRIMARY KEY(agent_id,id)
) STRICT;
CREATE TABLE IF NOT EXISTS documents (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, bytes BLOB NOT NULL,
    size INTEGER NOT NULL, created_at TIMESTAMP NOT NULL
);
CREATE VIRTUAL TABLE IF NOT EXISTS document_search USING fts4(
    document_id, section, page, text, title,
    notindexed=document_id, notindexed=section, notindexed=page,
    tokenize=unicode61 "remove_diacritics=2", prefix="3"
);

CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    type TEXT NOT NULL,
    agent_id TEXT NOT NULL DEFAULT '',
    data TEXT NOT NULL,
    created_at TIMESTAMP NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f+00:00','now'))
);
CREATE INDEX IF NOT EXISTS event_owner ON events(agent_id,id);

-- Catalog identity is a pair, so model and provider IDs may contain any
-- delimiter. Account estimates survive temporary removal from discovery.
CREATE TABLE IF NOT EXISTS discovered_models (
    provider_id TEXT NOT NULL CHECK(provider_id<>''),
    model_id TEXT NOT NULL CHECK(model_id<>''),
    data TEXT NOT NULL CHECK(json_valid(data)
        AND json_type(data,'$.id') IS 'text' AND data->>'id'=model_id
        AND coalesce(nullif(data->>'providerId',''),provider_id)=provider_id),
    name TEXT AS (data->>'name') STORED,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f+00:00','now')),
    PRIMARY KEY(provider_id,model_id)
) WITHOUT ROWID, STRICT;
CREATE INDEX IF NOT EXISTS models_by_name ON discovered_models(provider_id,name,model_id);
CREATE TABLE IF NOT EXISTS model_estimates (
    provider_id TEXT NOT NULL CHECK(provider_id<>''),
    model_id TEXT NOT NULL CHECK(model_id<>''),
    data TEXT NOT NULL CHECK(json_valid(data) AND json_type(data)='object'),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f+00:00','now')),
    PRIMARY KEY(provider_id,model_id)
) WITHOUT ROWID, STRICT;

-- A missing row inherits installation defaults. A row with no released
-- models denies all global conversation models, even after a restart.
CREATE TABLE IF NOT EXISTS conversation_policy (
    id INTEGER PRIMARY KEY CHECK(id=1),
    revision INTEGER NOT NULL CHECK(revision>0),
    defaults TEXT NOT NULL CHECK(json_valid(defaults) AND json_type(defaults)='object')
) STRICT;
CREATE TABLE IF NOT EXISTS released_models (
    provider_id TEXT NOT NULL CHECK(provider_id<>''),
    model_id TEXT NOT NULL CHECK(model_id<>''),
    default_effort TEXT NOT NULL,
    position INTEGER NOT NULL UNIQUE CHECK(position>=0),
    PRIMARY KEY(provider_id,model_id)
) WITHOUT ROWID, STRICT;

CREATE VIEW IF NOT EXISTS release_policy AS
    SELECT json_object('revision',revision,'defaults',json(defaults),'configured',json('true'),'presets',json((
        SELECT json_group_array(json_object(
            'providerId',provider_id,'modelId',model_id,'reasoningLevel',default_effort) ORDER BY position)
        FROM released_models))) AS data
    FROM conversation_policy;
CREATE TRIGGER IF NOT EXISTS publish_releases INSTEAD OF INSERT ON release_policy BEGIN
    SELECT CASE WHEN json_type(new.data,'$.configured') IS NOT 'true'
        OR json_type(new.data,'$.presets') NOT IN ('array','null')
        THEN raise(ABORT,'invalid release policy') END;
    SELECT CASE WHEN coalesce(new.data->>'revision',0) IS NOT
        coalesce((SELECT revision FROM conversation_policy),0)
        THEN raise(ABORT,'model releases changed, reopen the form') END;
    INSERT INTO conversation_policy VALUES(1,1,new.data->'defaults')
        ON CONFLICT(id) DO UPDATE SET revision=revision+1,defaults=excluded.defaults;
    DELETE FROM released_models;
    INSERT INTO released_models
        SELECT value->>'providerId',value->>'modelId',coalesce(value->>'reasoningLevel',''),key
        FROM json_each(new.data,'$.presets') WHERE type<>'null';
END;

-- Old encodings are preserved for auditing, never consulted for authorization.
CREATE TABLE IF NOT EXISTS imported_settings (
    name TEXT PRIMARY KEY, value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS target_grants (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK(kind IN ('machine','pool')),
    target_id TEXT NOT NULL,
    PRIMARY KEY(user_id,kind,target_id),
    FOREIGN KEY(kind,target_id) REFERENCES targets(kind,id) ON DELETE CASCADE
) STRICT;
CREATE INDEX IF NOT EXISTS granted_target ON target_grants(kind,target_id);
