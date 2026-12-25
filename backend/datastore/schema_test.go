package datastore

import (
	"database/sql"
	"path/filepath"
	"strings"
	"testing"
)

func TestCurrentSchemaReopensWithoutMigrationsOrDataChanges(t *testing.T) {
	path := filepath.Join(t.TempDir(), "current.duckdb")
	store, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}

	key, err := store.GenerateSSHKey()
	if err != nil {
		t.Fatal(err)
	}

	if err := store.SetSetting("example", "retained"); err != nil {
		t.Fatal(err)
	}

	var migrations int
	if err := store.db.QueryRow("SELECT count(*) FROM sqlite_master WHERE name='__migrations'").Scan(&migrations); err != nil ||
		migrations != 0 {
		t.Fatal("historical migrations were initialized", migrations, err)
	}

	if err := store.Close(); err != nil {
		t.Fatal(err)
	}

	store, err = Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()

	if value, err := store.Setting("example"); err != nil || value != "retained" {
		t.Fatal(value, err)
	}

	if _, err := store.PrivateKey(key.ID); err != nil {
		t.Fatal("reopen lost key", err)
	}

	next, err := store.GenerateSSHKey()
	if err != nil || next.ID <= key.ID {
		t.Fatal("reopen reset the key sequence", next.ID, err)
	}
}

func TestIncompatibleDevelopmentSchemaFailsAtomically(t *testing.T) {
	path := filepath.Join(t.TempDir(), "foreign.sqlite")
	db, err := sql.Open("sqlite3", path)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()

	db.SetMaxOpenConns(1)

	if _, err := db.Exec("CREATE TABLE private_ssh_keys(id INTEGER); INSERT INTO private_ssh_keys VALUES (42)"); err != nil {
		t.Fatal(err)
	}

	if _, err := initializeSchema(path, false); err == nil ||
		!strings.Contains(err.Error(), "incompatible development database") {
		t.Fatal(err)
	}

	var retained, created int
	if err := db.QueryRow("SELECT id FROM private_ssh_keys").Scan(&retained); err != nil || retained != 42 {
		t.Fatal("failed initialization changed data", retained, err)
	}

	if err := db.QueryRow("SELECT count(*) FROM sqlite_master WHERE name='conversations'").Scan(&created); err != nil ||
		created != 0 {
		t.Fatal("failed initialization left partial tables", created, err)
	}
}

func TestRejectDamagedGrantSchemaBeforeRepair(t *testing.T) {
	for name, change := range map[string]string{
		"lost grants":        "DROP TABLE conversation_grants",
		"wrong primary key":  "DROP TABLE conversation_grants; CREATE TABLE conversation_grants(conversation_id TEXT,user_id TEXT,permission TEXT)",
		"weakened view":      "DROP VIEW authorized_conversations; CREATE VIEW authorized_conversations AS SELECT *, 'owner' AS permission FROM active_conversations",
		"missing revocation": "DROP TRIGGER grant_invite",
	} {
		t.Run(name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "broken.sqlite")
			store, err := Open(path)
			if err != nil {
				t.Fatal(err)
			}
			if _, err = store.db.Exec("DROP INDEX resource_recovery;" + change); err != nil {
				t.Fatal(err)
			}
			if err = store.Close(); err != nil {
				t.Fatal(err)
			}
			if reopened, err := Open(path); err == nil {
				reopened.Close()
				t.Fatal("accepted damaged grants")
			}
			db, err := sql.Open("sqlite3", path)
			if err != nil {
				t.Fatal(err)
			}
			defer db.Close()
			var n int
			if err := db.QueryRow("SELECT count(*) FROM sqlite_schema WHERE name='resource_recovery'").Scan(&n); err != nil || n != 0 {
				t.Fatal("failed startup changed schema", n, err)
			}
		})
	}
}

func allDocuments() string {
	var parts []string
	for _, table := range layout.Tables {
		parts = append(parts, "SELECT kind,id FROM "+table)
	}
	return strings.Join(parts, " UNION ALL ")
}

func TestRejectDamagedHistoricalSharesBeforeMigration(t *testing.T) {
	for _, schema := range []string{"", "CREATE TABLE conversation_recipients(group_id TEXT,user_id TEXT,permission TEXT);"} {
		path := filepath.Join(t.TempDir(), "broken-v9.sqlite")
		store, err := Open(path)
		if err != nil {
			t.Fatal(err)
		}
		if _, err = store.db.Exec(previousPolicies + schema + "PRAGMA user_version=9"); err != nil {
			t.Fatal(err)
		}
		store.Close()
		if db, err := Open(path); err == nil {
			db.Close()
			t.Fatal("missing or malformed historical shares were ignored")
		}
	}
}
