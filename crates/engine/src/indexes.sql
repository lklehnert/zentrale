CREATE TRIGGER IF NOT EXISTS forget_provider_models AFTER DELETE ON model_catalog
WHEN OLD.kind='provider' BEGIN
    DELETE FROM discovered_models WHERE provider_id=OLD.id;
    DELETE FROM model_estimates WHERE provider_id=OLD.id;
END;
CREATE INDEX IF NOT EXISTS conversation_changes ON transcript(parent_id,message_id,id) WHERE kind='file_change';
-- Prefix with both equalities so SQLite can seek before reading large agent
-- documents, even on a fresh installation without planner statistics.
CREATE INDEX IF NOT EXISTS conversation_main ON conversations(kind,role,parent_id,created_at,id) WHERE kind='agent' AND role='main';
CREATE INDEX IF NOT EXISTS chat_holders ON conversations(owner_id) WHERE kind='agent' AND parent_id='' AND role='main';
CREATE INDEX IF NOT EXISTS chat_workspace_account ON placements(account_id) WHERE kind='chat_workspace';
CREATE INDEX IF NOT EXISTS account_usage_day ON usage_ledger(billed_to,created_at);
CREATE INDEX IF NOT EXISTS resource_usage_provider_day ON usage_ledger(provider_id, created_at);
CREATE INDEX IF NOT EXISTS resource_recovery ON work_queue(kind,parent_id,created_at,id) WHERE recoverable=1;
CREATE INDEX IF NOT EXISTS conversation_recovery ON conversations(state) WHERE kind='agent' AND state IN ('running','waiting','interrupted');

CREATE VIEW IF NOT EXISTS execution_targets AS
    SELECT id,kind,owner_id,created_at,data FROM targets
    WHERE kind IN ('machine','pool') AND coalesce(data->>'jumpHostOnly',0)=0;
CREATE TRIGGER IF NOT EXISTS revoke_private_target AFTER UPDATE OF data ON targets
WHEN new.kind IN ('machine','pool') AND
    (coalesce(new.owner_id,'')<>'' OR coalesce(new.data->>'jumpHostOnly',0)<>0)
BEGIN
    DELETE FROM target_grants WHERE kind=new.kind AND target_id=new.id;
END;
