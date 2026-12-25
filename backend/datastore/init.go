package datastore

import (
	"database/sql"
	"net/url"
	"os"
	"path/filepath"
	"sync"
	"sync/atomic"

	_ "github.com/lklehnert/zentrale/internal/native"
)

// One database and one ordinary connection pool. SQLite WAL coordinates short
// write transactions and concurrent readers without application-wide DB locks.
type Instance struct {
	path                      string
	codexStateDirectory       string
	db                        *sql.DB
	temporary                 string
	readQueries               atomic.Uint64
	closeOnce                 sync.Once
	closeErr                  error
	closed                    atomic.Bool
	credentialMu              sync.Mutex
	credentialKey             []byte
	identityOnce              sync.Once
	identityID, identityToken string
	identityError             error
}

func (i *Instance) readDB() *sql.DB        { i.readQueries.Add(1); return i.db }
func (i *Instance) ReadQueryCount() uint64 { return i.readQueries.Load() }

func Open(path string) (*Instance, error) {
	requested := path
	temporary := ""
	if path == "" || path == ":memory:" {
		// Disposable WAL files give tests production concurrency semantics,
		// avoiding the different locking rules of shared-cache in-memory SQLite.
		file, err := os.CreateTemp("", "zentrale-*.sqlite")
		if err != nil {
			return nil, err
		}
		path, temporary = file.Name(), file.Name()
		_ = file.Close()
	}
	cleanup := func() {
		if temporary != "" {
			for _, suffix := range []string{"", "-wal", "-shm"} {
				_ = os.Remove(temporary + suffix)
			}
		}
	}
	abs, err := filepath.Abs(path)
	if err != nil {
		cleanup()
		return nil, err
	}
	if err := initializeSchema(abs); err != nil {
		cleanup()
		return nil, err
	}
	address := url.URL{Scheme: "file", Path: abs}
	options := url.Values{"mode": {"rw"}, "_busy_timeout": {"5000"}, "_foreign_keys": {"on"}, "_txlock": {"immediate"}, "_synchronous": {"FULL"}, "_loc": {"UTC"}}
	db, err := sql.Open("sqlite3", address.String()+"?"+options.Encode())
	if err != nil {
		cleanup()
		return nil, err
	}
	db.SetMaxOpenConns(16)
	db.SetMaxIdleConns(8)
	if err := db.Ping(); err != nil {
		_ = db.Close()
		cleanup()
		return nil, err
	}
	if temporary == "" {
		requested = abs
	}
	return &Instance{path: requested, codexStateDirectory: abs + ".codex", db: db, temporary: temporary}, nil
}

func (i *Instance) Close() error {
	if i == nil {
		return nil
	}
	i.closeOnce.Do(func() {
		i.closed.Store(true)
		if i.db != nil {
			i.closeErr = i.db.Close()
		}
		if i.temporary != "" {
			for _, suffix := range []string{"", "-wal", "-shm"} {
				_ = os.Remove(i.temporary + suffix)
			}
			_ = os.RemoveAll(i.CodexStateDirectory())
		}
	})
	return i.closeErr
}
func (i *Instance) Closed() bool { return i == nil || i.closed.Load() || i.db == nil }

func (i *Instance) CodexStateDirectory() string { return i.codexStateDirectory }
