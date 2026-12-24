package datastore

import (
	"context"

	"github.com/lklehnert/zentrale/domain"
)

func (i *Instance) MessageHistory(ctx context.Context, agentID string) ([]domain.Message, error) {
	return queryResourceRows[domain.Message](ctx, i, `SELECT data FROM transcript
		WHERE kind='message' AND parent_id=? ORDER BY created_at,id`, agentID)
}
