package datastore

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

// ImportSQLite runs before startup. A server never upgrades a database in
// place and never sees the new path until all SQL and file checks have passed.
func ImportSQLite(ctx context.Context, source, destination string) (map[string]int64, error) {
	return importDatabase(ctx, source, destination, copySQLite)
}

func copySQLite(ctx context.Context, source string, store *Instance) (map[string]int64, error) {
	// The stopped source may be on a read-only mount. A clean file needs no
	// SQLite locks or sidecars. Recover outstanding WAL/rollback pages only
	// on a private scratch copy, never against the source volume.
	src := url.URL{Scheme: "file", Path: source, RawQuery: "mode=ro&immutable=1"}
	for _, suffix := range []string{"-wal", "-journal"} {
		info, err := os.Lstat(source + suffix)
		if os.IsNotExist(err) || err == nil && info.Size() == 0 && info.Mode().IsRegular() {
			continue
		}
		if err != nil || !info.Mode().IsRegular() {
			return nil, fmt.Errorf("invalid SQLite sidecar %s", suffix)
		}
		if src.Path == source {
			dir, err := os.MkdirTemp(filepath.Dir(store.path), ".zentrale-recovery-*")
			if err != nil {
				return nil, err
			}
			defer os.RemoveAll(dir)
			src.Path, src.RawQuery = filepath.Join(dir, "snapshot"), "mode=rw"
			if err := copyPrivateFile(source, src.Path); err != nil {
				return nil, err
			}
		}
		if err := copyPrivateFile(source+suffix, src.Path+suffix); err != nil {
			return nil, err
		}
	}
	tx, err := store.db.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	if _, err := tx.ExecContext(ctx, "ATTACH DATABASE ? AS prior", src.String()); err != nil {
		return nil, fmt.Errorf("open SQLite snapshot: %w", err)
	}
	for _, name := range []string{"user_version", "application_id"} {
		var n int
		if err := tx.QueryRowContext(ctx, "PRAGMA prior."+name).Scan(&n); err != nil {
			return nil, err
		}
		if n != 0 {
			return nil, errors.New("source must be an unversioned Zentrale SQLite database")
		}
	}
	var check string
	if err := tx.QueryRowContext(ctx, "PRAGMA prior.quick_check").Scan(&check); err != nil {
		return nil, err
	}
	if check != "ok" {
		return nil, errors.New("source integrity check failed")
	}

	// Reject extra or missing tables, including user-defined views, instead
	// of reporting success while omitting unrecognized data.
	var count, unsupported int
	if err := tx.QueryRowContext(ctx, `SELECT count(*),count(*) FILTER(WHERE type NOT IN ('table','virtual'))
        FROM pragma_table_list WHERE schema='prior' AND type<>'shadow' AND name NOT GLOB 'sqlite_*'`).Scan(&count, &unsupported); err != nil {
		return nil, err
	}
	if unsupported != 0 || count != len(layout.Sources) {
		return nil, errors.New("source contains missing or unrecognized tables or views")
	}
	counts := map[string]int64{}
	for _, table := range layout.Sources {
		src, dst := table.Name, table.Target
		if err := matchColumns(ctx, tx, src, dst); err != nil {
			return nil, err
		}
		if src == "users" {
			if _, err := tx.ExecContext(ctx, layout.ArchiveAccounts); err != nil {
				return nil, fmt.Errorf("archive account permissions: %w", err)
			}
		}
		if src == "resources" {
			kinds, err := queryIDs(tx.QueryContext(ctx, "SELECT DISTINCT kind FROM prior.resources"))
			if err != nil {
				return nil, err
			}
			for _, kind := range kinds {
				table := tableFor(kind)
				count, err := copyAndCompare(ctx, tx, src, table, " WHERE s.kind=?", kind)
				if err != nil {
					return nil, fmt.Errorf("migrate %s: %w", table, err)
				}
				counts[table] += count
				counts[src] += count
			}
		} else {
			count, err := copyAndCompare(ctx, tx, src, dst, "")
			if err != nil {
				return nil, fmt.Errorf("migrate %s: %w", src, err)
			}
			counts[src] = count
		}
	}
	if _, err := tx.ExecContext(ctx, `DELETE FROM main.sqlite_sequence WHERE name IN ('events','private_ssh_keys');
        INSERT INTO main.sqlite_sequence(name,seq) SELECT name,seq FROM prior.sqlite_sequence
        WHERE name IN ('events','private_ssh_keys')`); err != nil {
		return nil, err
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	return counts, nil
}

func importColumns(ctx context.Context, tx *sql.Tx, schema, table string) ([]string, error) {
	// Include unexpected generated columns in a source mismatch. The current
	// schema derives its own indexes and receives only the stored payload.
	return queryIDs(tx.QueryContext(ctx, "SELECT name FROM pragma_table_xinfo(?,?) WHERE hidden=0 OR (? AND hidden>1) ORDER BY cid", table, schema, schema == "prior"))
}

func matchColumns(ctx context.Context, tx *sql.Tx, source, target string) error {
	prior, err := importColumns(ctx, tx, "prior", source)
	if err != nil {
		return err
	}
	current, err := importColumns(ctx, tx, "main", target)
	if err != nil {
		return err
	}
	if source == "users" {
		current = slices.Insert(current, 5, "can_create_projects")
	}
	if len(current) == 0 || !slices.Equal(prior, current) {
		return fmt.Errorf("unsupported columns in %s", source)
	}
	return nil
}

// Preserve row IDs too, including FTS document numbers. Comparing by rowid
// avoids sorting the full history or collecting BLOBs in application memory.
func copyAndCompare(ctx context.Context, tx *sql.Tx, src, dst, filter string, args ...any) (int64, error) {
	columns, err := importColumns(ctx, tx, "main", dst)
	if err != nil {
		return 0, err
	}
	projection := "rowid," + strings.Join(columns, ",")
	from := " FROM prior." + src + " AS s"
	insert := "INSERT INTO main." + dst + "(" + projection + ") SELECT " + projection + from + filter
	result, err := tx.ExecContext(ctx, insert, args...)
	if err != nil {
		return 0, err
	}
	n, err := result.RowsAffected()
	if err != nil {
		return 0, err
	}
	checks := []string{"d.rowid=s.rowid"}
	for _, name := range columns {
		checks = append(checks, "d."+name+" IS s."+name+" COLLATE BINARY")
	}
	compare := "SELECT count(*),count(d.rowid)" + from + " LEFT JOIN main." + dst + " AS d ON " + strings.Join(checks, " AND ") + filter
	var expected, matched int64
	if err := tx.QueryRowContext(ctx, compare, args...).Scan(&expected, &matched); err != nil {
		return 0, err
	}
	if n != expected || matched != expected {
		return 0, fmt.Errorf("verification failed: expected %d, copied %d, identical %d", expected, n, matched)
	}
	return n, nil
}
