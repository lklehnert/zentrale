package datastore

import (
	"context"
	"database/sql"
	"encoding/json"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

// Publish the agent and its initial grants in one statement, after any
// external source lookup has completed. Never upsert a new conversation.
func (i *Instance) InsertConversation(user, owner string, chat domain.Agent) error {
	data, err := json.Marshal(chat)
	if err != nil {
		return err
	}
	var id string
	return i.db.QueryRow(layout.CreateConversation, chat.ID, chat.ProjectID, string(data), resourceCreatedAt(), user, owner).Scan(&id)
}

// BeginAgentDeletion hides the family and records stop requests in the same
// transaction. Recovery must never reattach a job belonging to a deleted agent.
func (i *Instance) BeginAgentDeletion(ids []string, jobStops []ResourceWrite) error {
	if len(ids) == 0 {
		return nil
	}
	targets, err := json.Marshal(ids)
	if err != nil {
		return err
	}
	tx, err := i.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`UPDATE conversations SET kind='agent_deletion'
		WHERE kind='agent' AND id IN (SELECT value FROM json_each(?))`, string(targets)); err != nil {
		return err
	}
	if err := writeResources(tx, jobStops); err != nil {
		return err
	}
	return tx.Commit()
}

func (i *Instance) PendingAgentDeletions(ctx context.Context) ([]string, error) {
	return queryIDs(i.readDB().QueryContext(ctx, "SELECT id FROM conversations WHERE kind='agent_deletion' ORDER BY created_at,id"))
}

func (i *Instance) ProjectHasDeletedAgents(id string) (bool, error) {
	if id == "" {
		return false, nil
	}
	var pending bool
	err := i.readDB().QueryRow(`SELECT EXISTS(SELECT 1 FROM conversations WHERE kind='agent_deletion' AND parent_id=?)`, id).Scan(&pending)
	return pending, err
}

// PurgeDeletedAgent runs after local workers have released their pins. Queue
// remote cleanup before removing the metadata it needs, then purge in batches.
func (i *Instance) PurgeDeletedAgent(ctx context.Context, id string) error {
	tx, err := i.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	var pending bool
	if err := tx.QueryRow("SELECT EXISTS(SELECT 1 FROM conversations WHERE kind='agent_deletion' AND id=?)", id).Scan(&pending); err != nil || !pending {
		return err
	}
	ownedVM := "json_extract(data,'$.agentId')=?"
	if err := queueVMRemovals(tx, ownedVM, id); err != nil {
		return err
	}
	if err := queueShortChatRemovals(tx, "(?)", []any{id}); err != nil {
		return err
	}
	if _, err := tx.Exec("DELETE FROM placements WHERE kind='microvm' AND "+ownedVM, id); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	if err := i.purgeAgentRows(ctx, id); err != nil {
		return err
	}
	_, err = i.db.ExecContext(ctx, "DELETE FROM conversations WHERE kind='agent_deletion' AND id=?", id)
	return err
}

// WriteAgentRun publishes status and phase together. A retiring engine may
// finish after the replacement has claimed the same agent during a rollout.
func (instance *Instance) WriteAgentRun(owner, status, failure string, state domain.AgentRunState, begin bool) (bool, error) {
	if instance == nil || instance.Closed() {
		return false, errClosed
	}
	phase, err := json.Marshal(state)
	if err != nil {
		return false, err
	}
	tx, err := instance.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	update := `UPDATE conversations SET data=json_set(data,'$.status',?,'$.error',?) WHERE kind='agent' AND id=?`
	args := []any{status, failure, state.AgentID}
	if !begin {
		if owner == "" {
			update += ` AND json_extract(data,'$.status') IN ('running','waiting')`
		} else {
			update += ` AND EXISTS (SELECT 1 FROM work_queue worker
				WHERE worker.kind='agent_worker' AND worker.id=conversations.id AND worker.data=json_quote(?))`
			args = append(args, owner)
		}
	}
	result, err := tx.Exec(update, args...)
	if err != nil {
		return false, err
	}
	count, err := result.RowsAffected()
	if err != nil || count == 0 {
		if err == nil && begin {
			err = sql.ErrNoRows
		}
		return false, err
	}
	if _, err := tx.Exec(`INSERT INTO work_queue(kind,id,parent_id,data,created_at) VALUES ('agent_run',?,?,?,?)
		ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data`,
		state.AgentID, state.AgentID, string(phase), resourceCreatedAt()); err != nil {
		return false, err
	}
	// Ownership belongs to the local worker, independent of the agent record's
	// settings and history updates. An empty owner is reserved for recovery.
	if begin {
		_, err = tx.Exec(`INSERT INTO work_queue(kind,id,parent_id,data,created_at) VALUES ('agent_worker',?,?,json_quote(?),?)
			ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data`,
			state.AgentID, state.AgentID, owner, resourceCreatedAt())
	} else {
		_, err = tx.Exec(`DELETE FROM work_queue WHERE kind='agent_worker' AND id=?`, state.AgentID)
	}
	if err != nil {
		return false, err
	}
	if err := tx.Commit(); err != nil {
		return false, err
	}
	return true, nil
}

func (instance *Instance) RemoveAgents(ids []string) error {
	if instance == nil || instance.Closed() {
		return errClosed
	}

	transaction, err := instance.db.Begin()
	if err != nil {
		return err
	}
	defer transaction.Rollback()

	if err := removeAgents(transaction, ids); err != nil {
		return err
	}
	if err := transaction.Commit(); err != nil {
		return err
	}
	for _, id := range ids {
		// Startup prunes any directory left after a committed deletion.
		_ = instance.removeCodexState(id)
	}
	return nil
}

func removeAgents(transaction *sql.Tx, ids []string) error {
	// One pass per table and bounded parameter batches, independent of family size.
	for start := 0; start < len(ids); start += 200 {
		batch := ids[start:min(start+200, len(ids))]
		args := make([]any, len(batch))
		for n, id := range batch {
			args[n] = id
		}
		in := "(" + strings.TrimSuffix(strings.Repeat("?,", len(batch)), ",") + ")"
		if err := queueVMRemovals(transaction, "json_extract(data,'$.agentId') IN "+in, args...); err != nil {
			return err
		}
		if err := queueShortChatRemovals(transaction, in, args); err != nil {
			return err
		}
		if _, err := transaction.Exec("DELETE FROM attachments WHERE agent_id IN "+in, args...); err != nil {
			return err
		}
		if err := detachAgentUsage(transaction, in, args); err != nil {
			return err
		}
		keys := make([]any, 0, len(batch)*2)
		for _, id := range batch {
			keys = append(keys, agentSSHKeyPrefix+id+"/hybrid", agentSSHKeyPrefix+id+"/compatible")
		}
		if _, err := transaction.Exec("DELETE FROM credential_records WHERE name IN ("+strings.TrimSuffix(strings.Repeat("?,", len(keys)), ",")+")", keys...); err != nil {
			return err
		}

		all := append(append(append([]any{}, args...), args...), args...)
		for _, table := range layout.Tables {
			if table == "usage_ledger" {
				continue
			}
			if _, err := transaction.Exec("DELETE FROM "+table+" WHERE (kind='agent' AND id IN "+in+") OR parent_id IN "+in+" OR json_extract(data,'$.agentId') IN "+in, all...); err != nil {
				return err
			}
		}
		if _, err := transaction.Exec("DELETE FROM events WHERE agent_id IN "+in, args...); err != nil {
			return err
		}
	}

	return nil
}

func queueShortChatRemovals(tx *sql.Tx, in string, args []any) error {
	// Queue every explicitly used target, including ones no longer selected.
	// Keep the receipt until remote cleanup succeeds, even after a restart.
	if _, err := tx.Exec(`UPDATE placements SET kind='short_chat_cleanup',parent_id=''
		WHERE kind='chat_workspace' AND parent_id IN `+in, args...); err != nil {
		return err
	}
	_, err := tx.Exec(`INSERT INTO placements(kind,id,parent_id,data)
	 SELECT 'short_chat_cleanup',a.id,'',json_object('id',a.id,'ownerId',vm.id,
	 'memberId',json_extract(vm.data,'$.memberId'))
	 FROM conversations a JOIN placements vm ON vm.kind='short_chat_vm_placement'
	 AND vm.id=json_extract(a.data,'$.chatOwnerId')
	 WHERE a.kind IN ('agent','agent_deletion') AND a.id IN `+in+`
	 AND coalesce(json_extract(a.data,'$.projectId'),'')=''
	 AND json_extract(a.data,'$.role')='main' AND a.parent_id=''
	 ON CONFLICT(kind,id) DO NOTHING`, args...)
	return err
}

func (instance *Instance) PendingShortChatCleanup() ([]map[string]any, error) {
	return instance.queryResources(`SELECT data FROM placements WHERE kind='short_chat_cleanup'
	 AND (json_extract(data,'$.retryAt') IS NULL OR julianday(json_extract(data,'$.retryAt'))<=julianday('now'))
	 ORDER BY created_at,id LIMIT 100`)
}

// The outbox and logical deletion commit together. Cleanup survives restarts;
// its ownership fields deliberately do not refer to the deleted resource rows.
func queueVMRemovals(tx *sql.Tx, condition string, args ...any) error {
	_, err := tx.Exec(`INSERT INTO placements(kind,id,parent_id,data)
	 SELECT 'vm_cleanup',id,'',json_object('id',id,'ownerId',json_extract(data,'$.agentId'),
	 'targetProjectId',json_extract(data,'$.projectId'),'machineId',json_extract(data,'$.machineId'),
	 'targetConfiguration',(SELECT target.data FROM targets target WHERE
	  (target.kind='machine' AND target.id=json_extract(vm.data,'$.machineId')) OR
	  (target.kind='pool' AND target.id=substr(json_extract(vm.data,'$.machineId'),1,instr(json_extract(vm.data,'$.machineId'),'/')-1))),
	 'workspace',json_extract(data,'$.workspace')) FROM placements vm WHERE kind='microvm' AND `+condition+`
	 ON CONFLICT(kind,id) DO NOTHING`, args...)
	return err
}

// ProjectMicroVMs returns each VM receipt under its storage key. Older
// receipts may have an agent parent, and the JSON does not contain the key.
func (instance *Instance) ProjectMicroVMs(projectID string) (map[string]json.RawMessage, error) {
	if instance == nil || instance.Closed() {
		return nil, errClosed
	}
	rows, err := instance.readDB().Query(`SELECT id,data FROM placements WHERE kind='microvm'
	 AND json_extract(data,'$.projectId')=?`, projectID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	records := make(map[string]json.RawMessage)
	for rows.Next() {
		var id, data string
		if err := rows.Scan(&id, &data); err != nil {
			return nil, err
		}
		records[id] = json.RawMessage(data)
	}
	return records, rows.Err()
}

func (instance *Instance) PendingVMCleanup() ([]map[string]any, error) {
	if instance.Closed() {
		return nil, errClosed
	}
	return instance.queryResources(`SELECT data FROM placements WHERE kind='vm_cleanup'
	 AND (json_extract(data,'$.retryAt') IS NULL OR julianday(json_extract(data,'$.retryAt'))<=julianday('now'))
	 ORDER BY created_at,id LIMIT 100`)
}
