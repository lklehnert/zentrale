package datastore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

// SaveUsage stores ownership alongside the cost in the same transaction. Keep
// attribution out of the agent's Usage API and per-request events.
func (instance *Instance) SaveUsage(usage domain.Usage, agent domain.Agent) error {
	if instance == nil || instance.Closed() {
		return errClosed
	}

	if usage.ID == "" || usage.AgentID != agent.ID {
		return errors.New("invalid usage record")
	}

	data, err := json.Marshal(usage)
	if err != nil {
		return err
	}
	_, err = instance.db.Exec(layout.Usage.Save, usage.ID, usage.AgentID, string(data), agent.ProjectID, agent.ChatOwnerID, domain.InitialUserID, resourceCreatedAt())
	return err
}

// detachAgentUsage freezes any provable legacy attribution before deletion.
// Retain accounting data but not links to deleted agents or traces.
func detachAgentUsage(tx *sql.Tx, in string, agentIDs []any) error {
	_, err := detachUsage(context.Background(), tx, in, -1, agentIDs)
	return err
}

func detachUsage(ctx context.Context, db interface {
	ExecContext(context.Context, string, ...any) (sql.Result, error)
}, in string, limit int, agentIDs []any) (int64, error) {
	args := append(append([]any{}, agentIDs...), limit, sql.Named("initial_user", domain.InitialUserID))
	result, err := db.ExecContext(ctx, strings.Replace(layout.Usage.Detach, "@ids@", in, 1), args...)
	if err != nil {
		return 0, err
	}
	return result.RowsAffected()
}
