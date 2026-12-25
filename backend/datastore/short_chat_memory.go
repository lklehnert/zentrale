package datastore

/*
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
#include <stddef.h>
char *zentrale_memory(_GoString_,bool,_GoString_,_GoString_,_GoString_,bool,_GoString_,_GoString_,_GoString_);
char *zentrale_recall(_GoString_,size_t);
void zentrale_free(char *);
*/
import "C"

import (
	"context"
	"encoding/json"
	"errors"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

var ErrShortChatMemoryChanged = errors.New("short chat memory changed. Reload and try again")

const shortChatMemoryQuery = `SELECT coalesce(m.enabled, 1), coalesce(m.revision, 0), coalesce(m.entries, '[]')
    FROM users AS u LEFT JOIN account_memory AS m ON m.user_id=u.id WHERE u.id=? AND NOT u.disabled`

type MemoryEdit struct {
	Revision         int
	Action, ID, Text string
}

func (instance *Instance) ShortChatMemory(ctx context.Context, owner string) (m domain.ShortChatMemory, err error) {
	var entries string
	if err = instance.readDB().QueryRowContext(ctx, shortChatMemoryQuery, owner).Scan(&m.Enabled, &m.Revision, &entries); err == nil {
		err = json.Unmarshal([]byte(entries), &m.Entries)
	}
	return
}

func (instance *Instance) Recall(ctx context.Context, owner string, window int) (prompt string, revision int, enabled bool, err error) {
	var entries string
	if err = instance.readDB().QueryRowContext(ctx, shortChatMemoryQuery, owner).Scan(&enabled, &revision, &entries); err != nil || !enabled {
		return
	}
	raw := C.zentrale_recall(entries, C.size_t(max(0, window)))
	if raw == nil {
		return "", 0, false, errors.New("invalid memory entries")
	}
	defer C.zentrale_free(raw)
	return C.GoString(raw), revision, true, nil
}

// The receipt, account settings and edit all belong to one SQLite transaction.
// Only the dispatcher can provide a chat and input ID. Manual edits never can.
func (instance *Instance) EditMemory(ctx context.Context, owner, chat, input string, edit MemoryEdit) (m domain.ShortChatMemory, pending bool, err error) {
	tx, err := instance.db.BeginTx(ctx, nil)
	if err != nil {
		return
	}
	defer tx.Rollback()
	var entries, receipt string
	if err = tx.QueryRowContext(ctx, shortChatMemoryQuery, owner).Scan(&m.Enabled, &m.Revision, &entries); err != nil {
		return
	}
	if m.Revision != edit.Revision {
		return m, false, ErrShortChatMemoryChanged
	}
	if chat != "" {
		err = tx.QueryRowContext(ctx, layout.MemoryReceipt, input, chat, owner).Scan(&receipt)
		if err != nil {
			return
		}
	}
	raw := C.zentrale_memory(entries, C.bool(m.Enabled), edit.Action, edit.ID, edit.Text, C.bool(chat != ""), receipt, domain.NewID(), time.Now().UTC().Format(time.RFC3339Nano))
	defer C.zentrale_free(raw)
	var result struct {
		Error                     string
		Changed, Enabled, Pending bool
		Entries                   json.RawMessage
	}
	if err = json.Unmarshal([]byte(C.GoString(raw)), &result); err != nil {
		return
	}
	if result.Error != "" {
		return m, false, errors.New(result.Error)
	}
	if result.Changed {
		m.Revision++
		m.Enabled = result.Enabled
		entries = string(result.Entries)
	}
	if err = json.Unmarshal([]byte(entries), &m.Entries); err != nil || !result.Changed {
		return m, result.Pending, err
	}
	_, err = tx.ExecContext(ctx, `INSERT INTO account_memory(user_id,enabled,revision,entries) VALUES (?,?,?,?)
        ON CONFLICT(user_id) DO UPDATE SET enabled=excluded.enabled,revision=excluded.revision,entries=excluded.entries`,
		owner, m.Enabled, m.Revision, entries)
	if err != nil {
		return
	}
	return m, result.Pending, tx.Commit()
}
