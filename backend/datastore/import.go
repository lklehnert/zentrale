package datastore

/*
#include "../agent/libzentrale_engine.h"
typedef struct ZentraleImport ZentraleImport;
char *zentrale_import_begin(_GoString_ source, _GoString_ target,_GoString_ nonce,int sqlite, ZentraleImport **stage);
char *zentrale_import_sessions(ZentraleImport *);
char *zentrale_import_publish(ZentraleImport *,int key);
void zentrale_import_free(ZentraleImport *);
void zentrale_free(char *);
*/
import "C"

import (
	"context"
	"crypto/rand"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"os"
)

type importPaths struct {
	Source, Input, Database string
	Plan                    struct {
		Prepare, Validate, Finish string
		Tables                    []struct {
			Name, Target, SQL, Check, Parameters string
			Width                                int
		}
	}
}

func (p importPaths) validate(ctx context.Context, tx *sql.Tx) error {
	var matched bool
	if err := tx.QueryRowContext(ctx, p.Plan.Validate).Scan(&matched); err != nil {
		return err
	}
	if !matched {
		return errors.New("source contains missing or unrecognized tables, views or columns")
	}
	return nil
}

const (
	duckDBSource = iota
	sqliteSource
)

type snapshotReader func(context.Context, importPaths, *Instance) (map[string]int64, error)

// Rust owns the isolated staging directory, WAL recovery copies and final
// no-replace publication. Only the database driver sees the credential key.
func importDatabase(ctx context.Context, source, destination string, format int, read snapshotReader) (map[string]int64, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	var stage *C.ZentraleImport
	raw := C.zentrale_import_begin(source, destination, rand.Text(), C.int(format), &stage)
	defer C.zentrale_free(raw)
	if stage == nil {
		return nil, errors.New(C.GoString(raw))
	}
	defer C.zentrale_import_free(stage)
	var paths importPaths
	if err := json.Unmarshal([]byte(C.GoString(raw)), &paths); err != nil {
		return nil, err
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	store, err := Open(paths.Database)
	if err != nil {
		return nil, err
	}
	defer store.Close()
	if _, err := store.db.ExecContext(ctx, paths.Plan.Prepare); err != nil {
		return nil, err
	}
	counts, err := read(ctx, paths, store)
	if err != nil {
		return nil, err
	}
	if err := store.importGrants(ctx); err != nil {
		return nil, fmt.Errorf("migrate grants: %w", err)
	}
	key, err := readCredentialKey(paths.Source + ".credentials.key")
	if err != nil && (!os.IsNotExist(err) || counts["credential_records"] != 0) {
		return nil, fmt.Errorf("original credential key required: %w", err)
	}
	defer clear(key)
	if err := verifyImport(ctx, store, key); err != nil {
		return nil, err
	}
	var busy, frames, written int
	if err := store.db.QueryRowContext(ctx, "PRAGMA main.wal_checkpoint(TRUNCATE)").Scan(&busy, &frames, &written); err != nil {
		return nil, err
	}
	if busy != 0 || frames != written {
		return nil, errors.New("could not checkpoint imported database")
	}
	if err := store.Close(); err != nil {
		return nil, err
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	var hasKey C.int
	if len(key) > 0 {
		if err := os.WriteFile(paths.Database+".credentials.key", key, 0600); err != nil {
			return nil, err
		}
		hasKey = 1
	}
	if failure := C.zentrale_import_sessions(stage); failure != nil {
		defer C.zentrale_free(failure)
		return nil, fmt.Errorf("copy native conversations: %s", C.GoString(failure))
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if failure := C.zentrale_import_publish(stage, hasKey); failure != nil {
		defer C.zentrale_free(failure)
		return nil, fmt.Errorf("publish import: %s", C.GoString(failure))
	}
	return counts, nil
}

func verifyImport(ctx context.Context, store *Instance, key []byte) error {
	var status string
	if err := store.db.QueryRowContext(ctx, "PRAGMA main.integrity_check").Scan(&status); err != nil {
		return err
	}
	if status != "ok" {
		return errors.New("target integrity check failed")
	}
	var foreign int
	if err := store.db.QueryRowContext(ctx, "SELECT 1 FROM pragma_foreign_key_check LIMIT 1").Scan(&foreign); !errors.Is(err, sql.ErrNoRows) {
		return errors.New("target foreign key check failed")
	}
	if key == nil {
		return nil
	}
	store.credentialKey = key
	box, err := store.credentialCipher()
	if err != nil {
		return err
	}
	rows, err := store.db.QueryContext(ctx, "SELECT name,ciphertext FROM credential_records")
	if err != nil {
		return err
	}
	defer rows.Close()
	for rows.Next() {
		var name string
		var ciphertext []byte
		if err := rows.Scan(&name, &ciphertext); err != nil {
			return err
		}
		plaintext, err := box.Open(nil, nil, ciphertext, []byte("zentrale/credential/v1/"+name))
		clear(plaintext)
		if err != nil {
			return errors.New("original key cannot authenticate an imported credential")
		}
	}
	return rows.Err()
}
