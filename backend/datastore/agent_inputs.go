package datastore

import (
	"context"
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
		if _, err := tx.Exec("DELETE FROM "+tableFor(removal.Kind)+" WHERE kind=? AND id=?", removal.Kind, removal.ID); err != nil {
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
			`INSERT INTO `+tableFor(write.Kind)+`(kind,id,parent_id,data,created_at) VALUES (?,?,?,?,?) ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data,parent_id=excluded.parent_id`,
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
	return queryResourceRows[domain.AgentInput](context.Background(), instance, `SELECT data FROM work_queue WHERE kind='agent_input' AND parent_id=?
	    AND json_extract(data,'$.status') NOT IN ('completed','cancelled') ORDER BY created_at,id`, agentID)
}

func (instance *Instance) RecoverableAgentInputs(agentID string) ([]domain.AgentInput, error) {
	return queryResourceRows[domain.AgentInput](context.Background(), instance, `SELECT data FROM work_queue INDEXED BY resource_recovery
	    WHERE kind='agent_input' AND parent_id=? AND `+recoveryResources+` AND `+resumableInput+` ORDER BY created_at,id`, agentID)
}

// Keep the receipt order, checking both the indexed and embedded identity.
// Missing receipts must never import instructions from a different agent.
const receiptJoin = ` AS src CROSS JOIN work_queue AS r
    WHERE r.kind='agent_input' AND r.id=src.value AND r.parent_id=?
    AND r.data->>'agentId'=r.parent_id AND r.data->>'id'=r.id ORDER BY src.key`

// Read the active goal and its instructions in the same SQLite snapshot.
// Cancelled receipts still count if they were delivered before recovery.
func (i *Instance) ActiveGoalInputs(agentID string) ([]domain.AgentInput, error) {
	const source = `SELECT data->'sourceInputIds' FROM work_queue WHERE kind='goal' AND id=?
        AND data->>'agentId'=id AND data->>'status'='active'`
	return queryResourceRows[domain.AgentInput](context.Background(), i,
		"SELECT r.data FROM json_each(("+source+"))"+receiptJoin, agentID, agentID)
}

func (i *Instance) InputReceipts(agentID string, ids []string) ([]domain.AgentInput, error) {
	if len(ids) == 0 {
		return nil, nil
	}
	list, err := json.Marshal(ids)
	if err != nil {
		return nil, err
	}
	return queryResourceRows[domain.AgentInput](context.Background(), i, "SELECT r.data FROM json_each(?)"+receiptJoin, string(list), agentID)
}
