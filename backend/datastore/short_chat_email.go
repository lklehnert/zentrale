package datastore

import (
	"context"
	"encoding/json"

	"github.com/lklehnert/zentrale/domain"
)

const ShortChatEmailKind = "short_chat_email"

type EmailAttachment struct {
	Metadata domain.Attachment
	Bytes    []byte
}

// AcceptShortChatEmail reserves the mailbox ID and stores the whole initial
// chat turn in the same commit, so mailbox rescans can safely skip it.
func (i *Instance) AcceptShortChatEmail(receipt ResourceWrite, writes []ResourceWrite, attachments []EmailAttachment) (bool, error) {
	data, err := json.Marshal(receipt.Value)
	if err != nil {
		return false, err
	}
	tx, err := i.db.Begin()
	if err != nil {
		return false, err
	}
	defer tx.Rollback()
	result, err := tx.Exec(`INSERT INTO integrations(kind,id,parent_id,data,created_at) VALUES (?,?,?,?,?)
		ON CONFLICT(kind,id) DO NOTHING`, ShortChatEmailKind, receipt.ID, receipt.Parent, string(data), resourceCreatedAt())
	if err != nil {
		return false, err
	}
	if count, err := result.RowsAffected(); err != nil || count == 0 {
		return false, err
	}
	if err := writeResources(tx, writes); err != nil {
		return false, err
	}
	for _, file := range attachments {
		if err := insertAttachment(tx, file.Metadata, file.Bytes); err != nil {
			return false, err
		}
	}
	return true, tx.Commit()
}

func (i *Instance) ShortChatEmailReceipts(ctx context.Context, mailbox string) (map[string]bool, [][]byte, error) {
	rows, err := i.readDB().QueryContext(ctx, `SELECT id, CASE WHEN data->>'status' IN ('processing','ready','sending') THEN data END
		FROM integrations WHERE kind=? AND parent_id=? ORDER BY created_at,id`, ShortChatEmailKind, mailbox)
	if err != nil {
		return nil, nil, err
	}
	defer rows.Close()
	seen := make(map[string]bool)
	var pending [][]byte
	for rows.Next() {
		var id string
		var content []byte
		if err := rows.Scan(&id, &content); err != nil {
			return nil, nil, err
		}
		seen[id] = true
		if content != nil {
			pending = append(pending, content)
		}
	}
	return seen, pending, rows.Err()
}

func (i *Instance) UpdateShortChatEmail(id, from string, receipt any) (bool, error) {
	data, err := json.Marshal(receipt)
	if err != nil {
		return false, err
	}
	result, err := i.db.Exec(`UPDATE integrations SET data=? WHERE kind=? AND id=? AND data->>'status'=?`,
		string(data), ShortChatEmailKind, id, from)
	if err != nil {
		return false, err
	}
	count, err := result.RowsAffected()
	return count == 1, err
}
