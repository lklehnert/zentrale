package datastore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

type usageAttribution struct {
	UserID    string `json:"userId"`
	ProjectID string `json:"projectId"`
}

// SaveUsage stores ownership alongside the cost in the same transaction. Keep
// attribution out of the agent's Usage API and per-request events.
func (instance *Instance) SaveUsage(usage domain.Usage, agent domain.Agent) error {
	if instance == nil || instance.Closed() {
		return errClosed
	}

	if usage.ID == "" || usage.AgentID != agent.ID {
		return errors.New("invalid usage record")
	}

	tx, err := instance.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()

	attribution := usageAttribution{ProjectID: agent.ProjectID}
	if agent.ProjectID == "" {
		attribution.UserID = agent.ChatOwnerID
	} else {
		var project domain.Project
		err := tx.QueryRow(`SELECT coalesce(data->>'ownerId', '') FROM shared_workspaces WHERE kind='project' AND id=?`, agent.ProjectID).Scan(&project.OwnerID)
		if err == nil {
			attribution.UserID = project.Owner()
		} else if !errors.Is(err, sql.ErrNoRows) {
			return err
		}
	}

	data, err := json.Marshal(struct {
		domain.Usage
		Attribution usageAttribution `json:"attribution"`
	}{Usage: usage, Attribution: attribution})
	if err != nil {
		return err
	}

	if _, err := tx.Exec(`INSERT INTO usage_ledger(kind, id, parent_id, data, created_at) VALUES ('usage', ?, ?, ?, ?)`,
		usage.ID, usage.AgentID, string(data), resourceCreatedAt()); err != nil {
		return err
	}
	return tx.Commit()
}

// Explicit attribution is authoritative even if its IDs are empty. Legacy
// project usage can use Project.Owner() semantics only when both the agent
// and its project still exist; ownership transfers are not supported.
const attributionSelect = `SELECT usage.id, usage.created_at, usage.data,
	CASE
		WHEN json_type(usage.data, '$.attribution') IS NOT NULL THEN coalesce(usage.data->>'$.attribution.userId', '')
		WHEN project.id IS NOT NULL THEN coalesce(nullif(project.data->>'ownerId', ''), :initial_user)
		WHEN coalesce(agent.data->>'projectId', '') = '' THEN coalesce(agent.data->>'chatOwnerId', '')
		ELSE ''
	END AS user_id,
	CASE
		WHEN json_type(usage.data, '$.attribution') IS NOT NULL THEN coalesce(usage.data->>'$.attribution.projectId', '')
		ELSE coalesce(project.id, '')
	END AS project_id`

const attributionJoins = ` LEFT JOIN conversations AS agent ON agent.kind IN ('agent','agent_deletion','project_deletion_agent') AND agent.id=usage.parent_id
		AND json_type(usage.data, '$.attribution') IS NULL
	LEFT JOIN shared_workspaces AS project ON project.kind IN ('project','project_deletion') AND project.id=(agent.data->>'projectId')
		AND project.data IS NOT 'null'`

// detachAgentUsage freezes any provable legacy attribution before deletion.
// Retain accounting data but not links to deleted agents or traces.
func detachAgentUsage(tx *sql.Tx, in string, agentIDs []any) error {
	_, err := detachUsage(context.Background(), tx, in, -1, agentIDs)
	return err
}

func detachUsage(ctx context.Context, db interface {
	ExecContext(context.Context, string, ...any) (sql.Result, error)
}, in string, limit int, agentIDs []any) (int64, error) {
	args := append(append([]any{}, agentIDs...), limit, sql.Named("initial_user", (domain.Project{}).Owner()))
	result, err := db.ExecContext(ctx, `WITH ending_usage AS (
		SELECT * FROM usage_ledger WHERE kind='usage' AND parent_id IN `+in+` LIMIT ?
	), detached AS MATERIALIZED (`+attributionSelect+` FROM ending_usage AS usage`+attributionJoins+`)
		UPDATE usage_ledger AS usage SET parent_id='', data=json_remove(
			json_set(usage.data, '$.attribution', json_object('userId', detached.user_id, 'projectId', detached.project_id)),
			'$.agentId', '$.traceId')
		FROM detached WHERE usage.kind='usage' AND usage.id=detached.id`, args...)
	if err != nil {
		return 0, err
	}
	return result.RowsAffected()
}
