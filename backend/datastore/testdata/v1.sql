-- Unversioned production schema, excluding the optional recovery index.
CREATE TABLE IF NOT EXISTS private_ssh_keys (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    x509_data BLOB,
    purpose VARCHAR NOT NULL DEFAULT '',
    purpose_id VARCHAR NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS known_ssh_keys (x509_data BLOB PRIMARY KEY);
CREATE TABLE IF NOT EXISTS personal_ssh_keys (
    key_id INTEGER PRIMARY KEY REFERENCES private_ssh_keys(id) ON DELETE CASCADE,
    owner_id TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ssh_key_rotations (
    key_id INTEGER PRIMARY KEY REFERENCES private_ssh_keys(id) ON DELETE CASCADE,
    replacement BLOB NOT NULL,
    old_public TEXT NOT NULL DEFAULT '',
    routes TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS personal_known_ssh_keys (
    owner_id TEXT NOT NULL, x509_data BLOB NOT NULL,
    PRIMARY KEY(owner_id,x509_data)
);
CREATE TABLE IF NOT EXISTS settings (name VARCHAR PRIMARY KEY, value VARCHAR NOT NULL);
CREATE TABLE IF NOT EXISTS credential_records (name VARCHAR PRIMARY KEY, ciphertext BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS sessions (token_hash VARCHAR PRIMARY KEY, expires_at TIMESTAMP NOT NULL);
CREATE TABLE IF NOT EXISTS users (
    id TEXT PRIMARY KEY, username TEXT NOT NULL UNIQUE COLLATE NOCASE,
    name TEXT NOT NULL, role TEXT NOT NULL CHECK(role IN ('admin','user')),
    disabled BOOLEAN NOT NULL DEFAULT 0, can_create_projects BOOLEAN NOT NULL DEFAULT 0,
    monthly_token_limit INTEGER NOT NULL DEFAULT 0 CHECK(monthly_token_limit >= 0),
    monthly_cost_limit REAL NOT NULL DEFAULT 0 CHECK(monthly_cost_limit >= 0),
    password_hash TEXT NOT NULL DEFAULT '', oidc_issuer TEXT NOT NULL DEFAULT '', oidc_subject TEXT NOT NULL DEFAULT '',
    CHECK((password_hash <> '' AND oidc_issuer = '' AND oidc_subject = '') OR
          (password_hash = '' AND oidc_issuer <> '' AND oidc_subject <> ''))
);
CREATE UNIQUE INDEX IF NOT EXISTS users_oidc_identity ON users(oidc_issuer,oidc_subject) WHERE oidc_issuer <> '';
CREATE TABLE IF NOT EXISTS user_sessions (
    token_hash TEXT PRIMARY KEY, user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at TIMESTAMP NOT NULL
);
CREATE INDEX IF NOT EXISTS user_sessions_account ON user_sessions(user_id);
CREATE TABLE IF NOT EXISTS short_chat_memory (
    user_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    enabled BOOLEAN NOT NULL DEFAULT 1,
    revision INTEGER NOT NULL,
    entries TEXT NOT NULL CHECK(json_valid(entries) AND json_type(entries)='array')
);
CREATE TABLE IF NOT EXISTS attachment_blobs (
    agent_id VARCHAR NOT NULL, project_id VARCHAR NOT NULL, id VARCHAR NOT NULL,
    metadata TEXT NOT NULL CHECK(json_valid(metadata)), bytes BLOB NOT NULL,
    PRIMARY KEY(agent_id,id)
);
CREATE TABLE IF NOT EXISTS short_chat_documents (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, bytes BLOB NOT NULL,
    size INTEGER NOT NULL, created_at TIMESTAMP NOT NULL
);
CREATE VIRTUAL TABLE IF NOT EXISTS short_chat_reference_sections USING fts4(
    document_id, section, page, text, title,
    notindexed=document_id, notindexed=section, notindexed=page,
    tokenize=unicode61 "remove_diacritics=2", prefix="3"
);
CREATE TABLE IF NOT EXISTS resources (
    kind VARCHAR NOT NULL,
    id VARCHAR NOT NULL,
    parent_id VARCHAR NOT NULL DEFAULT '',
    data TEXT NOT NULL CHECK(json_valid(data)),
    created_at TIMESTAMP NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f+00:00','now')),
    PRIMARY KEY(kind, id)
);
CREATE INDEX IF NOT EXISTS resource_parent ON resources(kind,parent_id,created_at,id);
CREATE INDEX IF NOT EXISTS resource_usage_provider_day ON resources(json_extract(data,'$.providerId'),created_at)
    WHERE kind='usage';
CREATE INDEX IF NOT EXISTS resource_owner ON resources(parent_id,kind);
CREATE INDEX IF NOT EXISTS resource_agent ON resources(json_extract(data,'$.agentId'));
CREATE INDEX IF NOT EXISTS resource_project ON resources(json_extract(data,'$.projectId'));
CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    type VARCHAR NOT NULL,
    agent_id VARCHAR NOT NULL DEFAULT '',
    data VARCHAR NOT NULL,
    created_at TIMESTAMP NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f+00:00','now'))
);
CREATE INDEX IF NOT EXISTS event_owner ON events(agent_id,id);
