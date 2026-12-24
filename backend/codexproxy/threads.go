//go:build cgo

package codexproxy

import (
	"context"
	"database/sql"
	"errors"
	"fmt"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

type RPC interface {
	Call(ctx context.Context, method string, params, result any) error
}

type Chat struct {
	Record       domain.Agent
	ProviderID   string
	FirstInputID string
	HistoryBytes int
}

// OpenChat is called after the workspace is available and before sending a
// new input. The stored Zentrale chat ID and its transcript stay in place.
// Only the winning binding can receive the first Codex turn.
func OpenChat(ctx context.Context, store *datastore.Instance, rpc RPC, chat Chat, start, resume map[string]any) (datastore.CodexThread, error) {
	if chat.Record.ID == "" || chat.Record.Role != "main" || chat.Record.ParentID != "" || chat.ProviderID == "" {
		return datastore.CodexThread{}, errors.New("Codex requires a main chat and a provider")
	}
	bound, err := store.CodexThread(chat.Record.ID)
	if err == nil && bound.ProviderID == chat.ProviderID {
		return bound, resumeChat(ctx, rpc, chat, bound, resume)
	}
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return bound, err
	}
	previousID := bound.ThreadID

	history, err := store.CodexChatHistory(ctx, chat.Record.ID, chat.FirstInputID, historyLimit)
	if err != nil {
		return bound, err
	}
	var result struct {
		Thread struct {
			ID string `json:"id"`
		} `json:"thread"`
	}
	if err := rpc.Call(ctx, "thread/start", start, &result); err != nil {
		return bound, err
	}
	id := result.Thread.ID
	if id == "" {
		return bound, errors.New("Codex did not return a thread ID")
	}
	thread := datastore.CodexThread{ThreadID: id, ProviderID: chat.ProviderID, ActivityImported: true}
	keep := false
	defer func() {
		if !keep && ctx.Err() == nil {
			// A partial or losing thread has never received a live turn.
			_ = rpc.Call(ctx, "thread/archive", map[string]any{"threadId": id}, nil)
		}
	}()
	if err := Seed(ctx, rpc, id, history, chat.Record.Summary, chat.HistoryBytes); err != nil {
		return bound, err
	}
	bound, err = store.BindCodexThread(ctx, chat.Record.ID, previousID, thread)
	if err != nil {
		return bound, err
	}
	keep = bound == thread
	if !keep {
		return bound, resumeChat(ctx, rpc, chat, bound, resume)
	}
	return bound, nil
}

func resumeChat(ctx context.Context, rpc RPC, chat Chat, thread datastore.CodexThread, settings map[string]any) error {
	if thread.ProviderID != chat.ProviderID {
		return fmt.Errorf("Codex thread belongs to provider %q", thread.ProviderID)
	}
	params := make(map[string]any, len(settings)+2)
	for key, value := range settings {
		params[key] = value
	}
	params["threadId"] = thread.ThreadID
	params["excludeTurns"] = true
	return rpc.Call(ctx, "thread/resume", params, nil)
}
