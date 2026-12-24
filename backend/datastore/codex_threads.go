package datastore

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

const codexThreadKind = "codex_thread"

func (i *Instance) CodexChatDirectory(agentID string) string {
	digest := sha256.Sum256([]byte(agentID))
	return filepath.Join(i.CodexStateDirectory(), hex.EncodeToString(digest[:]))
}

func (i *Instance) removeCodexState(agentID string) error {
	return os.RemoveAll(i.CodexChatDirectory(agentID))
}

// Remove rollout directories left behind by a crash after a chat was deleted.
func (i *Instance) PruneCodexState() error {
	entries, err := os.ReadDir(i.CodexStateDirectory())
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	agents, err := queryIDs(i.readDB().Query(`SELECT id FROM conversations
		WHERE kind IN ('agent','agent_deletion','project_deletion_agent')`))
	if err != nil {
		return err
	}
	live := make(map[string]bool, len(agents))
	for _, id := range agents {
		live[filepath.Base(i.CodexChatDirectory(id))] = true
	}
	for _, entry := range entries {
		name := entry.Name()
		if !entry.IsDir() || live[name] || len(name) != sha256.Size*2 {
			continue
		}
		if _, err := hex.DecodeString(name); err != nil {
			continue
		}
		if err := os.RemoveAll(filepath.Join(i.CodexStateDirectory(), name)); err != nil {
			return err
		}
	}
	return nil
}

// Once a turn may have reached Codex, it may already have caused a side effect.
// Keep its transcript and close its live receipt, including older receipts
// without a marker showing that workspace preparation was still underway.
func (i *Instance) CloseInterruptedCodexWork() error {
	tx, err := i.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err := tx.Exec(`UPDATE work_queue INDEXED BY resource_recovery
		SET data=json_set(data,'$.status','cancelled')
		WHERE ` + recoveryResources + ` AND kind='agent_input' AND data->>'status'='active'
		AND coalesce(data->>'awaitingCodex',0)=0`); err != nil {
		return err
	}
	if _, err := tx.Exec(`UPDATE work_queue INDEXED BY resource_recovery
		SET data=json_set(data,'$.status','cancelled')
		WHERE ` + recoveryResources + ` AND kind='agent_input' AND ` + resumableInput + `
		AND EXISTS (SELECT 1 FROM conversations agent WHERE agent.kind='agent' AND agent.id=work_queue.parent_id
			AND agent.data->>'role' IN ('approver','subagent'))`); err != nil {
		return err
	}
	if _, err := tx.Exec(`UPDATE work_queue SET data=json_set(data,'$.status','withdrawn')
		WHERE kind='question' AND id GLOB 'codex-question-*' AND data->>'status'='open'`); err != nil {
		return err
	}
	return tx.Commit()
}

func (i *Instance) MarkCodexTurnStarting(ctx context.Context, agentID string) error {
	_, err := i.db.ExecContext(ctx, `UPDATE work_queue SET data=json_remove(data,'$.awaitingCodex')
		WHERE kind='agent_input' AND parent_id=? AND data->>'status'='active' AND data->>'awaitingCodex'=1`, agentID)
	return err
}

type CodexThread struct {
	ThreadID         string `json:"threadId"`
	ProviderID       string `json:"providerId"`
	ActivityImported bool   `json:"activityImported,omitempty"`
}

func (i *Instance) CodexThread(agentID string) (CodexThread, error) {
	var thread CodexThread
	err := i.Load(codexThreadKind, agentID, &thread)
	return thread, err
}

// ImportCodexActivities saves the thread's older tool steps at their original
// transcript positions. Keep live rows, including those from older versions.
func (i *Instance) ImportCodexActivities(ctx context.Context, agentID, threadID string, messages []domain.Message) error {
	tx, err := i.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()

	var current string
	if err := tx.QueryRowContext(ctx, `SELECT data->>'threadId' FROM runtime
		WHERE kind=? AND id=?`, codexThreadKind, agentID).Scan(&current); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return nil
		}
		return err
	}
	if current != threadID {
		return nil
	}

	for _, message := range messages {
		data, err := json.Marshal(message)
		if err != nil {
			return err
		}
		_, suffix, _ := strings.Cut(message.ID, ":")
		_, itemID, _ := strings.Cut(suffix, ":")
		// Old live IDs used "codex-tool:<response id>:<item id>".
		if _, err := tx.ExecContext(ctx, `INSERT INTO transcript(kind,id,parent_id,data,created_at)
			SELECT 'message',:id,:agent,:data,:at
			WHERE NOT EXISTS (SELECT 1 FROM transcript WHERE kind='message' AND parent_id=:agent
				AND id GLOB 'codex-tool:*' AND substr(id,12+instr(substr(id,12),':'))=:item)
			ON CONFLICT(kind,id) DO NOTHING`, sql.Named("id", message.ID), sql.Named("agent", agentID),
			sql.Named("data", string(data)), sql.Named("at", message.CreatedAt.UTC().Format(resourceTimeLayout)),
			sql.Named("item", itemID)); err != nil {
			return err
		}
	}
	if _, err := tx.ExecContext(ctx, `UPDATE runtime SET data=json_set(data,'$.activityImported',json('true'))
		WHERE kind=? AND id=?`, codexThreadKind, agentID); err != nil {
		return err
	}
	return tx.Commit()
}

// BindCodexThread publishes a fully prepared thread. If another worker bound
// the chat first, return its binding. A deleted chat cannot acquire a binding.
func (i *Instance) BindCodexThread(ctx context.Context, agentID, previousID string, thread CodexThread) (CodexThread, error) {
	if i == nil || i.Closed() {
		return CodexThread{}, errClosed
	}
	if thread.ThreadID == "" || thread.ProviderID == "" {
		return CodexThread{}, errors.New("Codex thread and provider are required")
	}
	data, err := json.Marshal(thread)
	if err != nil {
		return CodexThread{}, err
	}
	var persisted []byte
	err = i.db.QueryRowContext(ctx, `INSERT INTO runtime(kind,id,parent_id,data)
		SELECT ?,id,id,? FROM conversations
		WHERE kind='agent' AND id=? AND data->>'role'='main' AND coalesce(data->>'parentId','')=''
		ON CONFLICT(kind,id) DO UPDATE SET data=CASE
			WHEN runtime.data->>'threadId'=? THEN excluded.data
			ELSE runtime.data END
		RETURNING data`, codexThreadKind, string(data), agentID, previousID).Scan(&persisted)
	if err != nil {
		return CodexThread{}, err
	}
	var bound CodexThread
	err = json.Unmarshal(persisted, &bound)
	return bound, err
}

// CodexChatHistory reads a bounded suffix of human and assistant messages to
// seed a new thread. Its optional boundary is the first input Codex will receive
// in turn/start, so the import cannot send that input to the model twice.
func (i *Instance) CodexChatHistory(ctx context.Context, agentID, beforeID string, limit int) ([]domain.Message, error) {
	if i == nil || i.Closed() {
		return nil, errClosed
	}
	if beforeID != "" {
		var found int
		if err := i.readDB().QueryRowContext(ctx, `SELECT 1 FROM transcript
			WHERE kind='message' AND parent_id=? AND id=? AND data->>'role'='user'`,
			agentID, beforeID).Scan(&found); err != nil {
			return nil, fmt.Errorf("locate the first Codex input: %w", err)
		}
	}
	return queryResourceRows[domain.Message](ctx, i, `
		SELECT data FROM (
			SELECT data,created_at,id FROM transcript
			WHERE kind='message' AND parent_id=:agent AND data->>'role' IN ('user','assistant')
			AND (coalesce(data->>'content','')<>'' OR json_array_length(data,'$.attachments')>0)
			AND (:before='' OR (created_at,id)<(SELECT created_at,id FROM transcript
				WHERE kind='message' AND parent_id=:agent AND id=:before))
			ORDER BY created_at DESC,id DESC LIMIT :limit
		) ORDER BY created_at,id`, sql.Named("agent", agentID), sql.Named("before", beforeID), sql.Named("limit", max(0, limit)))
}

func (i *Instance) LatestCodexUserMessage(ctx context.Context, agentID string) (domain.Message, error) {
	messages, err := queryResourceRows[domain.Message](ctx, i, `SELECT data FROM transcript
		WHERE kind='message' AND parent_id=? AND data->>'role'='user'
		ORDER BY created_at DESC,id DESC LIMIT 1`, agentID)
	if err != nil || len(messages) == 0 {
		return domain.Message{}, err
	}
	return messages[0], nil
}
