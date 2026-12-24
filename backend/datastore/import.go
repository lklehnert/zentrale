package datastore

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
)

// Imports are offline. Stage the DB on the destination filesystem, authenticate
// every secret and publish its sidecars before the no-replace database link.
func importDatabase(ctx context.Context, source, destination string, copyData func(context.Context, string, *Instance) (map[string]int64, error)) (map[string]int64, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	source, err := filepath.EvalSymlinks(source)
	if err != nil {
		return nil, err
	}
	source, err = filepath.Abs(source)
	if err != nil {
		return nil, err
	}
	destination, err = filepath.Abs(destination)
	if err != nil {
		return nil, err
	}
	src, err := os.Stat(source)
	if err != nil || !src.Mode().IsRegular() {
		return nil, errors.New("source must be a regular file")
	}
	dir, err := filepath.EvalSymlinks(filepath.Dir(destination))
	if err != nil {
		return nil, err
	}
	destination = filepath.Join(dir, filepath.Base(destination))
	oldState, newState := source+".codex", destination+".codex"
	relative, err := filepath.Rel(oldState, destination)
	if err != nil || filepath.IsLocal(relative) {
		return nil, errors.New("destination inside source state")
	}
	for _, path := range []string{destination, destination + ".credentials.key", destination + "-shm", destination + "-wal", destination + "-journal", destination + ".codex"} {
		if _, err := os.Lstat(path); !os.IsNotExist(err) {
			return nil, fmt.Errorf("destination must not exist: %s", path)
		}
	}
	staging, err := os.CreateTemp(filepath.Dir(destination), ".zentrale-import-*.sqlite")
	if err != nil {
		return nil, err
	}
	stage := staging.Name()
	_ = staging.Close()
	defer func() {
		for _, suffix := range []string{"", "-wal", "-shm", "-journal", ".credentials.key"} {
			_ = os.Remove(stage + suffix)
		}
	}()
	store, err := Open(stage)
	if err != nil {
		return nil, err
	}
	defer store.Close()
	counts, err := copyData(ctx, source, store)
	if err != nil {
		return nil, err
	}
	key, err := readCredentialKey(source + ".credentials.key")
	if err != nil && (!os.IsNotExist(err) || counts["credential_records"] != 0) {
		return nil, fmt.Errorf("original credential key required: %w", err)
	}
	if err := verifyImport(ctx, store, key); err != nil {
		return nil, err
	}
	published := false
	if err := os.Mkdir(newState, 0700); err != nil {
		return nil, err
	}
	defer func() {
		if !published {
			_ = os.RemoveAll(destination + ".codex")
		}
	}()
	if err := copyCodexState(ctx, oldState, newState); err != nil {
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
	if err := syncImportFile(stage); err != nil {
		return nil, err
	}
	directory, err := os.Open(filepath.Dir(destination))
	if err != nil {
		return nil, err
	}
	defer directory.Close()
	// Publish complete, synced files without overwriting anything, key first.
	if len(key) > 0 {
		if err := os.WriteFile(stage+".credentials.key", key, 0600); err != nil {
			return nil, err
		}
		if err := syncImportFile(stage + ".credentials.key"); err != nil {
			return nil, err
		}
		if err := os.Link(stage+".credentials.key", destination+".credentials.key"); err != nil {
			return nil, err
		}
		// Make the key's directory entry durable before publishing the database.
		if err := directory.Sync(); err != nil {
			_ = os.Remove(destination + ".credentials.key")
			return nil, err
		}
	}
	if err := os.Link(stage, destination); err != nil {
		if len(key) > 0 {
			_ = os.Remove(destination + ".credentials.key")
		}
		return nil, err
	}
	published = true
	if err := directory.Sync(); err != nil {
		return nil, err
	}
	return counts, nil
}

func syncImportFile(path string) error {
	file, err := os.OpenFile(path, os.O_RDWR, 0)
	if err != nil {
		return err
	}
	defer file.Close()
	return file.Sync()
}

// A clone must have its own session files and locks. Never follow links out
// of the installation or include the worker's transient listening socket.
func copyCodexState(ctx context.Context, source, destination string) error {
	info, err := os.Lstat(source)
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		return err
	}
	if !info.IsDir() {
		return errors.New("invalid Codex state directory")
	}
	return filepath.WalkDir(source, func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if err := ctx.Err(); err != nil {
			return err
		}
		name, err := filepath.Rel(source, path)
		if err != nil {
			return err
		}
		if name == "." || name == ".worker.sock" && d.Type()&os.ModeSocket != 0 {
			return nil
		}
		dest := filepath.Join(destination, name)
		if d.IsDir() {
			return os.Mkdir(dest, 0700)
		}
		if !d.Type().IsRegular() {
			return errors.New("unexpected special file in Codex state")
		}
		return copyPrivateFile(path, dest)
	})
}

func copyPrivateFile(path, dest string) error {
	in, err := os.Open(path)
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(dest, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err != nil {
		return err
	}
	_, err = io.Copy(out, in)
	if err == nil {
		err = out.Sync()
	}
	return errors.Join(err, out.Close())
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
