package datastore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

var ErrShortChatMemoryChanged = errors.New("short chat memory changed; reload and try again")

const shortChatMemoryQuery = `SELECT coalesce(m.enabled, 1), coalesce(m.revision, 0), coalesce(m.entries, '[]')
	FROM users AS u LEFT JOIN account_memory AS m ON m.user_id=u.id WHERE u.id=? AND NOT u.disabled`

func scanShortChatMemory(row *sql.Row) (domain.ShortChatMemory, error) {
	var memory domain.ShortChatMemory
	var entries string
	if err := row.Scan(&memory.Enabled, &memory.Revision, &entries); err != nil {
		return memory, err
	}
	err := json.Unmarshal([]byte(entries), &memory.Entries)
	return memory, err
}

func (instance *Instance) ShortChatMemory(ctx context.Context, ownerID string) (domain.ShortChatMemory, error) {
	return scanShortChatMemory(instance.readDB().QueryRowContext(ctx, shortChatMemoryQuery, ownerID))
}

// Every writer starts from the same account-scoped revision. The immediate
// SQLite transaction serializes concurrent chats, HTTP edits and opt-outs.
func (instance *Instance) UpdateShortChatMemory(ctx context.Context, ownerID string, revision int, update func(*domain.ShortChatMemory) (bool, error)) (domain.ShortChatMemory, error) {
	tx, err := instance.db.BeginTx(ctx, nil)
	if err != nil {
		return domain.ShortChatMemory{}, err
	}
	defer tx.Rollback()
	memory, err := scanShortChatMemory(tx.QueryRowContext(ctx, shortChatMemoryQuery, ownerID))
	if err != nil {
		return memory, err
	}
	if memory.Revision != revision {
		return memory, ErrShortChatMemoryChanged
	}
	changed, err := update(&memory)
	if err != nil || !changed {
		return memory, err
	}
	memory.Revision++
	data, err := json.Marshal(memory.Entries)
	if err != nil {
		return memory, err
	}
	_, err = tx.ExecContext(ctx, `INSERT INTO account_memory(user_id,enabled,revision,entries) VALUES (?,?,?,?)
		ON CONFLICT(user_id) DO UPDATE SET enabled=excluded.enabled,revision=excluded.revision,entries=excluded.entries`,
		ownerID, memory.Enabled, memory.Revision, string(data))
	if err != nil {
		return memory, err
	}
	return memory, tx.Commit()
}
