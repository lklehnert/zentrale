-- Old databases store owners in source documents and cache recipients.
-- Only drop derived objects, then repopulate grants in the same transaction.
DROP TRIGGER IF EXISTS grant_chat_insert;
DROP TRIGGER IF EXISTS grant_chat_update;
DROP TRIGGER IF EXISTS grant_chat_delete;
DROP TRIGGER IF EXISTS grant_group_insert;
DROP TRIGGER IF EXISTS grant_group_update;
DROP TRIGGER IF EXISTS grant_group_delete;
DROP VIEW IF EXISTS imported_members;
DROP VIEW IF EXISTS grant_inputs;
DROP VIEW IF EXISTS conversation_owners;
DROP VIEW IF EXISTS workspace_owners;
DROP VIEW IF EXISTS authorized_conversations;
DROP VIEW IF EXISTS active_conversations;
DROP TRIGGER IF EXISTS grant_invite;
DROP TRIGGER IF EXISTS grant_role;
DROP TRIGGER IF EXISTS grant_revoke;
DROP VIEW IF EXISTS workspace_access;
DROP VIEW IF EXISTS grant_defaults;
DROP TRIGGER IF EXISTS grant_transfer;
DROP VIEW IF EXISTS grant_coverage;
DROP VIEW IF EXISTS conversation_shares;
DROP VIEW IF EXISTS initial_grants;
