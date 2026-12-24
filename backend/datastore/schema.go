package datastore

/*
#cgo LDFLAGS: ${SRCDIR}/../agent/libzentrale_engine.a
#include "../agent/libzentrale_engine.h"
char *zentrale_storage(void);
void zentrale_free(char *);
*/
import "C"

import (
	"database/sql"
	"encoding/json"
	"fmt"
)

type schemaPlan struct {
	Application, Version                                int
	DDL, ImportGrants, ExportThreads, Seed, Environment string
	Upgrades                                            map[int]struct{ Before, After string }
	Tables                                              []string
	Routes                                              map[string]string
}

// The plan is constant across all connections. There is no native call or
// JSON parsing on the database read/write path.
var layout = func() schemaPlan {
	raw := C.zentrale_storage()
	defer C.zentrale_free(raw)
	var plan schemaPlan
	if err := json.Unmarshal([]byte(C.GoString(raw)), &plan); err != nil {
		panic(err)
	}
	return plan
}()

func tableFor(kind string) string {
	if name := layout.Routes[kind]; name != "" {
		return name
	}
	return "extensions"
}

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
	} else if (version < 2 || version > layout.Version) || application != layout.Application {
		return fmt.Errorf("unsupported SQLite application or schema version %d", version)
	} else if err := checkTables(tx, version); err != nil {
		return err
	}
	upgrade := layout.Upgrades[version]
	if _, err := tx.Exec(upgrade.Before + layout.DDL + upgrade.After); err != nil {
		return fmt.Errorf("initialize schema: %w", err)
	}
	if version != layout.Version {
		if _, err := tx.Exec(fmt.Sprintf("PRAGMA application_id=%d; PRAGMA user_version=%d", layout.Application, layout.Version)); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func checkTables(tx *sql.Tx, version int) error {
	// CREATE IF NOT EXISTS does not validate pre-existing column layouts.
	queries := []string{
		"SELECT id,x509_data,purpose,purpose_id FROM private_ssh_keys LIMIT 0",
		"SELECT x509_data FROM known_ssh_keys LIMIT 0",
		"SELECT key_id,owner_id FROM personal_ssh_keys LIMIT 0",
		"SELECT key_id,replacement,old_public,routes FROM ssh_key_rotations LIMIT 0",
		"SELECT owner_id,x509_data FROM personal_known_ssh_keys LIMIT 0",
		"SELECT name,value FROM settings LIMIT 0",
		"SELECT scope,configured,defaults FROM model_policies LIMIT 0",
		"SELECT user_id,kind,target_id FROM target_grants LIMIT 0",
		"SELECT name,value FROM imported_settings LIMIT 0",
		"SELECT scope,position,provider_id,model_id,default_effort FROM model_releases LIMIT 0",
		"SELECT state,recoverable FROM work_queue LIMIT 0",
		"SELECT valid_owner,named,updated_at FROM conversations LIMIT 0",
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
	if version >= 4 {
		queries = append(queries, "SELECT id,retention,lifetime,target FROM conversation_defaults LIMIT 0")
	}
	if version >= 5 {
		queries = append(queries, "SELECT conversation_id,user_id,permission FROM conversation_grants LIMIT 0")
	} else if version >= 3 {
		queries = append(queries, "SELECT conversation_id,user_id,workspace_id,permission FROM conversation_grants LIMIT 0")
	}
	for _, table := range layout.Tables {
		queries = append(queries, "SELECT kind,id,parent_id,data,created_at FROM "+table+" LIMIT 0")
	}
	for _, query := range queries {
		if _, err := tx.Exec(query); err != nil {
			return fmt.Errorf("incompatible development database schema; no data was changed: %w", err)
		}
	}
	return nil
}
