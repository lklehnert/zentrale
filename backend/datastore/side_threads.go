package datastore

import (
	"context"
	"encoding/json"
	"time"
)

func (instance *Instance) AppendSideExchange(ctx context.Context, id, ownerID, agentID string, count int, exchange any, updatedAt time.Time) (bool, error) {
	if instance == nil || instance.Closed() {
		return false, errClosed
	}
	data, err := json.Marshal(exchange)
	if err != nil {
		return false, err
	}
	// Match the old exchange count to prevent an overlapping service instance
	// from replacing an answer written after this request started.
	result, err := instance.db.ExecContext(ctx, `UPDATE resources
		SET data=json_set(json_insert(data,'$.exchanges[#]',json(?)),'$.updatedAt',?)
		WHERE kind='side_thread' AND id=? AND parent_id=? AND data->>'ownerId'=?
		AND json_array_length(data,'$.exchanges')=?
		AND EXISTS (SELECT 1 FROM resources agent WHERE agent.kind='agent' AND agent.id=?)`,
		string(data), updatedAt.UTC().Format(time.RFC3339Nano), id, agentID, ownerID, count, agentID)
	if err != nil {
		return false, err
	}
	written, err := result.RowsAffected()
	return written == 1, err
}

func (instance *Instance) SideThreads(ownerID, agentID string, limit, offset int) ([]map[string]any, error) {
	return instance.queryResources(`SELECT json_object(
		'id',id,'agentId',parent_id,'updatedAt',data->>'updatedAt',
		'exchangeCount',json_array_length(data,'$.exchanges'),
		'title',substr(coalesce(data->>'$.exchanges[0].question',''),1,120))
		FROM resources WHERE kind='side_thread' AND parent_id=? AND data->>'ownerId'=?
		ORDER BY (data->>'updatedAt') DESC,id DESC LIMIT ? OFFSET ?`, agentID, ownerID, limit, offset)
}
