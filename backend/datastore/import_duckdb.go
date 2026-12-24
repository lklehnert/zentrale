//go:build duckdb_import

package datastore

import (
	"context"
	"database/sql"
	"fmt"
	"strings"
	"time"
)

// ImportDuckDB copies a consistent, read-only snapshot into a new SQLite file.
// It never opens the source for writing or replaces an existing destination.
// DuckDB is linked only into the explicitly tagged import command.
func ImportDuckDB(ctx context.Context, source, destination string) (map[string]int64, error) {
	return importDatabase(ctx, source, destination, copyDuckDB)
}

func copyDuckDB(ctx context.Context, source string, store *Instance) (map[string]int64, error) {
	old, err := sql.Open("duckdb", source+"?access_mode=read_only")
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
	tables := []struct{ name, columns string }{
		{"private_ssh_keys", "id,x509_data,purpose,purpose_id"},
		{"known_ssh_keys", "x509_data"}, {"settings", "name,value"},
		{"credential_records", "name,ciphertext"}, {"sessions", "token_hash,expires_at"},
		{"attachment_blobs", "agent_id,project_id,id,metadata,bytes"},
		{"resources", "kind,id,parent_id,data,created_at"},
		{"events", "id,type,agent_id,data,created_at"},
	}
	counts := map[string]int64{}
	for _, table := range tables {
		columns := strings.Split(table.columns, ",")
		projection := append([]string(nil), columns...)
		for n, column := range columns {
			if column == "data" || column == "metadata" {
				projection[n] = "CAST(" + column + " AS VARCHAR)"
			}
		}
		rows, err := snapshot.QueryContext(ctx, "SELECT "+strings.Join(projection, ",")+" FROM "+table.name)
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
				values := make([]any, len(columns))
				pointers := make([]any, len(columns))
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
				target := destinationTable(table.name)
				if table.name == "resources" {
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
					statement, err = tx.PrepareContext(ctx, "INSERT INTO "+target+" ("+table.columns+") VALUES ("+strings.TrimSuffix(strings.Repeat("?,", len(columns)), ",")+")")
					if err != nil {
						return err
					}
					statements[target] = statement
				}
				if _, err := statement.ExecContext(ctx, values...); err != nil {
					return err
				}
				counts[table.name]++
			}
			return rows.Err()
		}()
		if copyErr != nil {
			return nil, fmt.Errorf("copy %s: %w", table.name, copyErr)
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
	return counts, nil
}
