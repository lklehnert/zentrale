package datastore

import (
	"context"
	"encoding/json"

	"github.com/lklehnert/zentrale/domain"
)

func (i *Instance) MessageHistory(ctx context.Context, agentID string) ([]domain.Message, error) {
	return queryHistoryRows[domain.Message](ctx, i, `SELECT data FROM resources
		WHERE kind='message' AND parent_id=? ORDER BY created_at,id`, agentID)
}

func queryHistoryRows[T any](ctx context.Context, i *Instance, query string, args ...any) ([]T, error) {
	if i == nil || i.Closed() {
		return nil, errClosed
	}
	rows, err := i.readDB().QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var result []T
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
	return result, rows.Err()
}
