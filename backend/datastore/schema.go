package datastore

import (
	"database/sql"
	_ "embed"
	"fmt"
	"strings"
)

const applicationID = 0x5a454e54 // ZENT
const schemaVersion = 2

//go:embed schema.sql
var schemaSQL string

// Documents keep provider payloads and unknown fields byte-for-byte. Indexed
// domain columns are computed on write so they cannot drift from the document.
// Names here are constants: user input is never interpolated into SQL.
type collection struct {
	table, kinds, columns string
}

var collections = []collection{
	{"conversations", "agent agent_deletion project_deletion_agent", `
        owner_id TEXT AS (data->>'chatOwnerId') STORED,
        role TEXT AS (data->>'role') STORED,
        title TEXT AS (data->>'name') STORED,
        state TEXT AS (data->>'status') STORED,
        pinned INTEGER AS (coalesce(data->>'chatPinned',0)) STORED,
        vpn INTEGER AS (coalesce(data->>'requireVpn',0)) STORED,
        target TEXT AS (data->>'executionTarget') STORED,`},
	{"transcript", "message file_change tool_activity goal_history", `
        conversation_id TEXT AS (parent_id),
        role TEXT AS (data->>'role') STORED,
        message_id TEXT AS (CASE WHEN kind='file_change' THEN ` + changeMessage + ` ELSE id END),`},
	{"work_queue", "agent_input agent_stop goal job job_stop job_completion job_output agent_worker agent_run question approval goal_review", `
        conversation_id TEXT AS (parent_id),
        state TEXT AS (data->>'status') STORED,`},
	{"runtime", "codex_thread codex_reviewer policy_handover_ledger mcp_server inference_trace plan note", `
        conversation_id TEXT AS (parent_id),`},
	{"usage_ledger", "usage", `
        provider_id TEXT AS (data->>'providerId') STORED,
        model_id TEXT AS (data->>'modelId') STORED,
        billed_to TEXT AS (data->>'$.attribution.userId') STORED,`},
	{"model_catalog", "provider model model_policy model_metadata provider_login", `
        owner_id TEXT AS (data->>'ownerId') STORED,`},
	{"targets", "pool machine source repository_binding repository_host_key repository_checkout_history ssh_key_name agent_ssh_host agent_ssh_target", `
        owner_id TEXT AS (data->>'ownerId') STORED,`},
	{"placements", "microvm chat_workspace short_chat_vm_placement short_chat_cleanup vm_cleanup terminal_attachment editor_attachment", `
        member_id TEXT AS (data->>'memberId') STORED,
        account_id TEXT AS (data->>'ownerId') STORED,`},
	{"integrations", "short_chat_email git_account git_login huggingface_login file_share", `
        owner_id TEXT AS (data->>'ownerId') STORED,`},
	{"shared_workspaces", "project project_deletion project_storage project_workspace project_move project_maintenance", `
        owner_id TEXT AS (data->>'ownerId') STORED,
        archived INTEGER AS (coalesce(data->>'archived',0)) STORED,`},
	{"extensions", "", ""},
}

var collectionNames = func() map[string]string {
	names := make(map[string]string)
	for _, c := range collections {
		for _, k := range strings.Fields(c.kinds) {
			if names[k] != "" {
				panic("duplicate collection: " + k)
			}
			names[k] = c.table
		}
	}
	return names
}()

func tableFor(kind string) string {
	if name := collectionNames[kind]; name != "" {
		return name
	}
	return "extensions"
}

const storedColumns = "kind,id,parent_id,data,created_at"

func (c collection) create(tx *sql.Tx) error {
	allowed := ""
	if c.kinds != "" {
		allowed = " CHECK(kind IN ('" + strings.ReplaceAll(c.kinds, " ", "','") + "'))"
	}
	_, err := tx.Exec(fmt.Sprintf(`CREATE TABLE IF NOT EXISTS %[1]s (
        kind TEXT NOT NULL%[2]s,
        id TEXT NOT NULL, parent_id TEXT NOT NULL DEFAULT '',
        data TEXT NOT NULL CHECK(json_valid(data)),
        created_at TEXT NOT NULL DEFAULT (strftime('%%Y-%%m-%%d %%H:%%M:%%f+00:00','now')),
        %[3]s
        PRIMARY KEY(kind,id)
    ) STRICT;
    CREATE INDEX IF NOT EXISTS %[1]s_page ON %[1]s(kind,parent_id,created_at,id);
    CREATE INDEX IF NOT EXISTS %[1]s_parent ON %[1]s(parent_id);
    CREATE INDEX IF NOT EXISTS %[1]s_agent ON %[1]s(json_extract(data,'$.agentId')) WHERE json_extract(data,'$.agentId') IS NOT NULL AND json_extract(data,'$.agentId')<>parent_id;
    CREATE INDEX IF NOT EXISTS %[1]s_scope ON %[1]s(json_extract(data,'$.projectId')) WHERE json_extract(data,'$.projectId') IS NOT NULL AND json_extract(data,'$.projectId')<>parent_id;`, c.table, allowed, c.columns))
	return err
}

const indexes = `
CREATE INDEX IF NOT EXISTS conversation_changes ON transcript(parent_id,message_id,id) WHERE kind='file_change';
CREATE INDEX IF NOT EXISTS conversation_main ON conversations(parent_id,created_at,id) WHERE kind='agent' AND role='main';
CREATE INDEX IF NOT EXISTS chat_holders ON conversations(owner_id) WHERE kind='agent' AND parent_id='' AND role='main';
CREATE INDEX IF NOT EXISTS chat_workspace_account ON placements(account_id) WHERE kind='chat_workspace';
CREATE INDEX IF NOT EXISTS resource_usage_provider_day ON usage_ledger(provider_id, created_at);
CREATE INDEX IF NOT EXISTS resource_recovery ON work_queue(kind,parent_id,created_at,id) WHERE ` + recoveryResources + `;
CREATE INDEX IF NOT EXISTS conversation_recovery ON conversations(state) WHERE kind='agent' AND state IN ('running','waiting','interrupted');
`

func initializeSchema(db *sql.DB) error {
	tx, err := db.Begin()
	if err != nil {
		return fmt.Errorf("begin schema initialization: %w", err)
	}
	defer tx.Rollback()
	var application, version int
	if err := tx.QueryRow("PRAGMA application_id").Scan(&application); err != nil {
		return err
	}
	if err := tx.QueryRow("PRAGMA user_version").Scan(&version); err != nil {
		return err
	}
	if version == 0 && application == 0 {
		var existing bool
		if err := tx.QueryRow("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%')").Scan(&existing); err != nil {
			return err
		}
		if existing {
			return fmt.Errorf("incompatible development database schema; migrate to a new file with -migrate-from OLD -db NEW")
		}
	} else if version != schemaVersion || application != applicationID {
		return fmt.Errorf("unsupported SQLite application or schema version %d", version)
	} else if err := checkTables(tx); err != nil {
		return err
	}
	if _, err := tx.Exec(schemaSQL); err != nil {
		return fmt.Errorf("initialize schema: %w", err)
	}
	for _, c := range collections {
		if err := c.create(tx); err != nil {
			return fmt.Errorf("initialize %s: %w", c.table, err)
		}
	}
	if _, err := tx.Exec(indexes); err != nil {
		return fmt.Errorf("initialize indexes: %w", err)
	}
	if version == 0 {
		if _, err := tx.Exec(fmt.Sprintf("PRAGMA application_id=%d; PRAGMA user_version=%d", applicationID, schemaVersion)); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func checkTables(tx *sql.Tx) error {
	// CREATE IF NOT EXISTS does not validate pre-existing column layouts.
	queries := []string{
		"SELECT id,x509_data,purpose,purpose_id FROM private_ssh_keys LIMIT 0",
		"SELECT x509_data FROM known_ssh_keys LIMIT 0",
		"SELECT key_id,owner_id FROM personal_ssh_keys LIMIT 0",
		"SELECT key_id,replacement,old_public,routes FROM ssh_key_rotations LIMIT 0",
		"SELECT owner_id,x509_data FROM personal_known_ssh_keys LIMIT 0",
		"SELECT name,value FROM settings LIMIT 0",
		"SELECT name,ciphertext FROM credential_records LIMIT 0",
		"SELECT token_hash,expires_at FROM legacy_sessions LIMIT 0",
		"SELECT " + accountColumns + " FROM users LIMIT 0",
		"SELECT token_hash,user_id,expires_at FROM account_sessions LIMIT 0",
		"SELECT user_id,enabled,revision,entries FROM account_memory LIMIT 0",
		"SELECT id,type,agent_id,data,created_at FROM events LIMIT 0",
		"SELECT agent_id,project_id,id,metadata,bytes FROM attachments LIMIT 0",
		"SELECT id,name,bytes,size,created_at FROM documents LIMIT 0",
		"SELECT document_id, section, page, text, title FROM document_search LIMIT 0",
	}
	for _, c := range collections {
		queries = append(queries, "SELECT "+storedColumns+" FROM "+c.table+" LIMIT 0")
	}
	for _, query := range queries {
		if _, err := tx.Exec(query); err != nil {
			return fmt.Errorf("incompatible development database schema; no data was changed: %w", err)
		}
	}
	return nil
}
