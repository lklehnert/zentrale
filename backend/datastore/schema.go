package datastore

/*
#cgo LDFLAGS: ${SRCDIR}/../agent/libzentrale_engine.a
#include "../agent/libzentrale_engine.h"
char *zentrale_storage(void);
char *zentrale_consolidate_models(_GoString_ snapshot);
char *zentrale_model_policy(_GoString_ rows, int revision, size_t count, char **error);
void zentrale_free(char *);
*/
import "C"

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"sync"

	"github.com/lklehnert/zentrale/domain"
)

type schemaPlan struct {
	Account struct {
		ByID, ByName, Password, OIDC, List, HasUsers, ChatOwner                string
		First, Insert, Register, Update, Expire, Issue, Session, Valid, Logout string
	}
	Conversation struct {
		Create, Access, Header, Environment, ExportThreads, Directory, Sidebar, ByUser, ByWorkspace                                                   string
		Workspace, HasRecipients, Recipients, Share, Owned, Activity, VmExpired, Retire, Hosts, Owners, Expired, HasModel, PendingCleanup, Workspaces string
	}
	PreviousPolicy, ModelProviders, Releases string
	PublishModels, CatalogReady, Estimate    string
	KeyList, KeyUsage                        string
	Application, Version                     int
	Usage                                    struct{ Save, Report, Shared, Monthly, Detach, Summary string }
	Transcript, ToolCommand                  string
	DDL, ImportGrants, Seed                  string
	Upgrades                                 map[int]struct {
		Before, After string
		Models        bool
	}
	Tables                                    []string
	DescribeModels, SearchModels, CheckModels string
	Validate, Choice, MemoryReceipt           string
	Routes                                    map[string]string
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
	if upgrade.Models {
		if err := importReleases(tx, "v11:"); err != nil {
			return err
		}
	}
	if version != layout.Version {
		if err := checkTables(tx, layout.Version); err != nil {
			return err
		}
		if _, err := tx.Exec(fmt.Sprintf("PRAGMA application_id=%d; PRAGMA user_version=%d", layout.Application, layout.Version)); err != nil {
			return err
		}
	}
	return tx.Commit()
}

// Read all choices once. Rust validates and prepares the complete replacement
// before the revision-checked trigger changes any stored grants.
func (i *Instance) PublishReleases(policy domain.ModelPresetPolicy) error {
	if len(policy.Presets) > 1000 {
		return errors.New("select at most 1000 model presets")
	}
	choices, err := json.Marshal(policy.Choices())
	if err != nil {
		return err
	}
	var rows string
	if err = i.readDB().QueryRow(layout.Releases, string(choices), false).Scan(&rows); err != nil {
		return err
	}
	var failure *C.char
	value := C.zentrale_model_policy(rows, C.int(policy.Revision), C.size_t(len(policy.Presets)), &failure)
	if failure != nil {
		defer C.zentrale_free(failure)
		return errors.New(C.GoString(failure))
	}
	defer C.zentrale_free(value)
	_, err = i.db.Exec(publishReleases, C.GoString(value))
	return err
}

// Use the last live policy at upgrade, never a previously archived grant.
func importReleases(tx *sql.Tx, prefix string) error {
	var snapshot string
	if err := tx.QueryRow(layout.PreviousPolicy, prefix).Scan(&snapshot); err != nil {
		return err
	}
	merged := C.zentrale_consolidate_models(snapshot)
	if merged == nil {
		return fmt.Errorf("invalid model policy")
	}
	defer C.zentrale_free(merged)
	if data := C.GoString(merged); data != "" {
		_, err := tx.Exec(publishReleases, data)
		return err
	}
	return nil
}

// Ask the linked SQLite library to canonicalize the current DDL once.
// This connection owns no application data and closes before returning.
var expectedSchema = sync.OnceValues(func() (string, error) {
	db, err := sql.Open("sqlite3", ":memory:")
	if err != nil {
		return "", err
	}
	defer db.Close()
	db.SetMaxOpenConns(1)
	if _, err = db.Exec(layout.DDL); err != nil {
		return "", err
	}
	var catalog string
	err = db.QueryRow(`SELECT json_group_array(json_array(type,name,sql))
        FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*' AND sql IS NOT NULL AND (type<>'index' OR sql LIKE 'CREATE UNIQUE INDEX%')`).Scan(&catalog)
	return catalog, err
})

func checkTables(tx *sql.Tx, version int) error {
	catalog, err := expectedSchema()
	if err != nil {
		return err
	}
	var bad string
	err = tx.QueryRow(layout.Validate, catalog, version, layout.Version).Scan(&bad)
	if err == sql.ErrNoRows {
		return nil
	}
	if err != nil {
		return err
	}
	return fmt.Errorf("incompatible development database schema; missing or changed %s", bad)
}
