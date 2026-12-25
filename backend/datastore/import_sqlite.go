package datastore

import (
	"context"
	"errors"
	"fmt"
	"net/url"
)

// ImportSQLite runs before startup. A server never upgrades a database in
// place and never sees the new path until all SQL and file checks have passed.
func ImportSQLite(ctx context.Context, source, destination string) (map[string]int64, error) {
	return importDatabase(ctx, source, destination, sqliteSource, copySQLite)
}

func copySQLite(ctx context.Context, paths importPaths, store *Instance) (map[string]int64, error) {
	src := url.URL{Scheme: "file", Path: paths.Input, RawQuery: "mode=ro&immutable=1"}
	if paths.Input != paths.Source {
		src.RawQuery = "mode=rw"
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

	if err := paths.validate(ctx, tx); err != nil {
		return nil, err
	}
	counts := map[string]int64{}
	for _, table := range paths.Plan.Tables {
		result, err := tx.ExecContext(ctx, table.SQL)
		if err != nil {
			return nil, fmt.Errorf("migrate %s: %w", table.Target, err)
		}
		n, err := result.RowsAffected()
		if err != nil {
			return nil, err
		}
		var expected, matched int64
		if err := tx.QueryRowContext(ctx, table.Check).Scan(&expected, &matched); err != nil {
			return nil, err
		}
		if n != expected || matched != expected {
			return nil, fmt.Errorf("verify %s: expected %d, copied %d, identical %d", table.Target, expected, n, matched)
		}
		counts[table.Name] += n
		if table.Name == "resources" && n > 0 {
			counts[table.Target] = n
		}
	}
	var total int64
	if err := tx.QueryRowContext(ctx, "SELECT count(*) FROM prior.resources").Scan(&total); err != nil {
		return nil, err
	}
	if total != counts["resources"] {
		return nil, errors.New("resource routing mismatch")
	}
	if _, err := tx.ExecContext(ctx, paths.Plan.Finish); err != nil {
		return nil, err
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	return counts, nil
}
