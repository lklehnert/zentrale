package datastore

import (
	"database/sql"
	"encoding/json"

	"github.com/lklehnert/zentrale/domain"
)

type ResourceWrite struct {
	Kind   string
	ID     string
	Parent string

	Value any
}

// SaveResources commits a receipt, its message and instruction together. A
// crash must never acknowledge an input without preserving its exact contents.
func (instance *Instance) SaveResources(writes []ResourceWrite) error {
	return instance.ChangeResources(writes, nil)
}

type ResourceDelete struct{ Kind, ID string }

// ChangeResources publishes cascading configuration changes as one transaction.
func (instance *Instance) ChangeResources(writes []ResourceWrite, removals []ResourceDelete) error {
	if instance == nil || instance.Closed() {
		return errClosed
	}

	tx, err := instance.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()

	if err := writeResources(tx, writes); err != nil {
		return err
	}

	for _, removal := range removals {
		if removal.Kind == "microvm" {
			if err := queueVMRemovals(tx, "id=?", removal.ID); err != nil {
				return err
			}
		}
		if _, err := tx.Exec("DELETE FROM resources WHERE kind=? AND id=?", removal.Kind, removal.ID); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func writeResources(tx *sql.Tx, writes []ResourceWrite) error {
	for _, write := range writes {
		data, err := json.Marshal(write.Value)
		if err != nil {
			return err
		}

		if _, err := tx.Exec(
			`INSERT INTO resources(kind,id,parent_id,data,created_at) VALUES (?,?,?,?,?) ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data,parent_id=excluded.parent_id`,
			write.Kind,
			write.ID,
			write.Parent,
			string(data),
			resourceCreatedAt(),
		); err != nil {
			return err
		}
	}

	return nil
}

func (instance *Instance) AgentInputs(agentID string) ([]domain.AgentInput, error) {
	return instance.agentInputs(agentID, `SELECT data FROM resources WHERE kind='agent_input' AND parent_id=?
	    AND json_extract(data,'$.status') NOT IN ('completed','cancelled') ORDER BY created_at,id`)
}

func (instance *Instance) RecoverableAgentInputs(agentID string) ([]domain.AgentInput, error) {
	return instance.agentInputs(agentID, `SELECT data FROM resources INDEXED BY resource_recovery
	    WHERE kind='agent_input' AND parent_id=? AND `+recoveryResources+` AND `+resumableInput+` ORDER BY created_at,id`)
}

func (instance *Instance) agentInputs(agentID, query string) ([]domain.AgentInput, error) {
	if instance == nil || instance.Closed() {
		return nil, errClosed
	}

	rows, err := instance.readDB().Query(query, agentID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	inputs := []domain.AgentInput{}
	for rows.Next() {
		var data string
		if err := rows.Scan(&data); err != nil {
			return nil, err
		}

		var input domain.AgentInput
		if err := json.Unmarshal([]byte(data), &input); err != nil {
			return nil, err
		}

		inputs = append(inputs, input)
	}

	return inputs, rows.Err()
}
