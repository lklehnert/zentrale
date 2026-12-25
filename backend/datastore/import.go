package datastore

/*
#include "../agent/libzentrale_engine.h"
typedef struct ZentraleImport ZentraleImport;
char *zentrale_import_begin(_GoString_ source, _GoString_ target,_GoString_ nonce,int sqlite, ZentraleImport **stage);
char *zentrale_import_data(ZentraleImport *, _GoString_ source, char **counts);
void zentrale_import_cancel(ZentraleImport *);
char *zentrale_import_sessions(ZentraleImport *);
char *zentrale_import_publish(ZentraleImport *,int key);
void zentrale_import_free(ZentraleImport *);
void zentrale_free(char *);
*/
import "C"

import (
	"context"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"os"
)

type importPaths struct {
	stage                   *C.ZentraleImport
	Source, Input, Database string
	Plan                    struct {
		Prepare, Validate string
		Tables            []struct {
			Name, Target, SQL, Parameters string
			Width                         int
		}
	}
}

func ImportSQLite(ctx context.Context, source, destination string) (map[string]int64, error) {
	return importDatabase(ctx, source, destination, sqliteSource, copySQLite)
}

func copySQLite(ctx context.Context, paths importPaths, _ *Instance) (map[string]int64, error) {
	src := url.URL{Scheme: "file", Path: paths.Input, RawQuery: "mode=ro&immutable=1"}
	if paths.Input != paths.Source {
		src.RawQuery = "mode=rw"
	}
	return paths.migrate(ctx, src.String())
}

// Do not release or mutate the staging handle until the cancellation
// callback has finished. The native progress hook observes this flag.
func (p importPaths) migrate(ctx context.Context, source string) (map[string]int64, error) {
	done := make(chan struct{})
	stop := context.AfterFunc(ctx, func() {
		C.zentrale_import_cancel(p.stage)
		close(done)
	})
	var raw *C.char
	failure := C.zentrale_import_data(p.stage, source, &raw)
	if !stop() {
		<-done
	}
	defer C.zentrale_free(raw)
	defer C.zentrale_free(failure)
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if failure != nil {
		return nil, errors.New(C.GoString(failure))
	}
	if source == "" {
		return nil, nil
	}
	var counts map[string]int64
	err := json.Unmarshal([]byte(C.GoString(raw)), &counts)
	return counts, err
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
	paths := importPaths{stage: stage}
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
	counts, err := read(ctx, paths, store)
	if err != nil {
		return nil, err
	}
	if format == duckDBSource {
		if _, err := paths.migrate(ctx, ""); err != nil {
			return nil, err
		}
	}
	key, err := readCredentialKey(paths.Source + ".credentials.key")
	if err != nil && (!os.IsNotExist(err) || counts["credential_records"] != 0) {
		return nil, fmt.Errorf("original credential key required: %w", err)
	}
	defer clear(key)
	if err := verifyCredentials(ctx, store, key); err != nil {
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

func verifyCredentials(ctx context.Context, store *Instance, key []byte) error {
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
