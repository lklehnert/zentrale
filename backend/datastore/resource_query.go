package datastore

import (
	"context"
	"database/sql"
	"encoding/json"
)

func queryIDs(rows *sql.Rows, err error) ([]string, error) {
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var ids []string
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		ids = append(ids, id)
	}
	return ids, rows.Err()
}

// queryResources decodes a single JSON column from the read pool. Callers own
// filtering, ordering, bounds and projection; this boundary owns result-set
// cleanup and never returns a partially decoded collection on failure.
func (instance *Instance) queryResources(statement string, arguments ...any) ([]map[string]any, error) {
	return queryResourceRows[map[string]any](context.Background(), instance, statement, arguments...)
}

func queryResourceRows[T any](ctx context.Context, i *Instance, query string, args ...any) ([]T, error) {
	if i == nil || i.Closed() {
		return nil, errClosed
	}
	rows, err := i.readDB().QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	result := make([]T, 0)
	for rows.Next() {
		var data []byte
		if err := rows.Scan(&data); err != nil {
			return nil, err
		}
		var row T
		if err := json.Unmarshal(data, &row); err != nil {
			return nil, err
		}
		result = append(result, row)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	return result, nil
}
