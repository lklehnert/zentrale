//go:build duckdb_import

package datastore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"time"
)

// ImportDuckDB copies a consistent, read-only snapshot into a new SQLite file.
// It never opens the source for writing or replaces an existing destination.
// DuckDB is linked only into the explicitly tagged import command.
func ImportDuckDB(ctx context.Context, source, destination string) (map[string]int64, error) {
	return importDatabase(ctx, source, destination, copyDuckDB)
}

type importPaths struct {
	Input, Database string
	Plan            struct {
		Prepare, Validate string
		Tables            []struct {
			Name, Target, SQL, Parameters string
			Width                         int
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

func copyDuckDB(ctx context.Context, plan []byte) (map[string]int64, error) {
	var paths importPaths
	if err := json.Unmarshal(plan, &paths); err != nil {
		return nil, err
	}
	store, err := Open(paths.Database)
	if err != nil {
		return nil, err
	}
	defer store.Close()
	old, err := sql.Open("duckdb", paths.Input+"?access_mode=read_only")
	if err != nil {
		return nil, err
	}
	defer old.Close()
	old.SetMaxOpenConns(1)
	snapshot, err := old.BeginTx(ctx, nil)
	if err != nil {
		return nil, fmt.Errorf("open read-only DuckDB snapshot (stop Zentrale first): %w", err)
	}
	defer snapshot.Rollback()
	tx, err := store.db.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	if err := paths.validate(ctx, snapshot); err != nil {
		return nil, err
	}
	if _, err := tx.ExecContext(ctx, paths.Plan.Prepare); err != nil {
		return nil, err
	}
	counts := map[string]int64{}
	for _, table := range paths.Plan.Tables {
		rows, err := snapshot.QueryContext(ctx, table.SQL)
		if err != nil {
			return nil, err
		}
		copyErr := func() error {
			defer rows.Close()
			statements := make(map[string]*sql.Stmt)
			defer func() {
				for _, stmt := range statements {
					stmt.Close()
				}
			}()
			for rows.Next() {
				values := make([]any, table.Width)
				pointers := make([]any, table.Width)
				for n := range values {
					pointers[n] = &values[n]
				}
				if err := rows.Scan(pointers...); err != nil {
					return err
				}
				for n, value := range values {
					if instant, ok := value.(time.Time); ok {
						values[n] = instant.UTC()
					}
				}
				target := table.Target
				if table.Name == "resources" {
					kind, ok := values[0].(string)
					if !ok {
						return fmt.Errorf("invalid resource kind")
					}
					target = tableFor(kind)
					if at, ok := values[4].(time.Time); ok {
						values[4] = at.Format(resourceTimeLayout)
					}
				}
				statement := statements[target]
				if statement == nil {
					var err error
					statement, err = tx.PrepareContext(ctx, "INSERT INTO "+target+" "+table.Parameters)
					if err != nil {
						return err
					}
					statements[target] = statement
				}
				if _, err := statement.ExecContext(ctx, values...); err != nil {
					return err
				}
				counts[table.Name]++
			}
			return rows.Err()
		}()
		if copyErr != nil {
			return nil, fmt.Errorf("copy %s: %w", table.Name, copyErr)
		}
	}
	// Preserve sequence high-water marks even if the highest record was deleted.
	for _, sequence := range []struct{ table, name string }{{"private_ssh_keys", "private_ssh_key_ids"}, {"events", "event_ids"}} {
		var value sql.NullInt64
		if err := snapshot.QueryRowContext(ctx, "SELECT last_value FROM duckdb_sequences() WHERE sequence_name=?", sequence.name).Scan(&value); err != nil && err != sql.ErrNoRows {
			return nil, err
		}
		if value.Valid {
			if _, err := tx.ExecContext(ctx, "DELETE FROM sqlite_sequence WHERE name=?", sequence.table); err != nil {
				return nil, err
			}
			if _, err := tx.ExecContext(ctx, "INSERT INTO sqlite_sequence(name,seq) VALUES (?,?)", sequence.table, value.Int64); err != nil {
				return nil, err
			}
		}
	}
	if err := tx.Commit(); err != nil {
		return nil, err
	}
	return counts, store.Close()
}
