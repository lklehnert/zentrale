package agent

import (
	"context"
	"log/slog"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

const shortChatDay = 24 * time.Hour

func (engine *Engine) pruneShortChats(ctx context.Context, now time.Time) {
	settings, err := engine.ShortChatSettings()
	if err != nil || settings.RetentionDays < 1 || settings.RetentionDays > maxShortChatDays {
		return
	}

	retention := time.Duration(settings.RetentionDays) * shortChatDay
	cutoff := now.Add(-retention)
	unpinnedCutoff := now.Add(-retention / 2)
	const pageSize = 100
	for after := ""; ctx.Err() == nil; {
		// Inputs, branches and pin changes share this lock. Keep selection
		// and deletion together, but release the lock between batches.
		engine.configMu.Lock()
		rows, err := engine.Store.ExpiredShortChats(cutoff, unpinnedCutoff, after, pageSize)
		for _, row := range rows {
			after = stringArg(row, "id")
			selected, err := engine.agentRemovalTargets(after)
			if err != nil || engine.agentsAreBusy(selected) {
				continue
			}
			if err := engine.removeAgentRecords(after, selected); err != nil {
				slog.Warn("failed to prune a short chat", "agent", after, "error", err)
			}
		}
		engine.configMu.Unlock()

		if err != nil {
			slog.Warn("failed to list expired short chats", "error", err)
			return
		}
		if len(rows) < pageSize {
			return
		}
	}
}

// Use the recorded host even if the user's current placement later changes.
// This also retires workspace copies whose branch was never published.
func (engine *Engine) cleanupShortChatDirectories(ctx context.Context) {
	rows, err := engine.Store.PendingShortChatCleanup()
	if err != nil {
		return
	}

	for _, row := range rows {
		if ctx.Err() != nil {
			return
		}
		key, ownerID := stringArg(row, "id"), stringArg(row, "ownerId")
		chatID := stringArg(row, "chatId")
		if chatID == "" {
			chatID = key
		}
		scope, directory := engine.shortChatWorkspace(domain.Agent{ID: chatID, ChatOwnerID: ownerID})
		operation := engine.shortChatOperation(scope)
		select {
		case operation.gate <- struct{}{}:
			// A branch may have committed since we read the queue. Never
			// remove a workspace based only on the earlier snapshot.
			if engine.Store.Load("short_chat_cleanup", key, &row) != nil {
				operation.Unlock()
				continue
			}
			err := engine.removeShortChatDirectory(ctx, stringArg(row, "memberId"), ownerID, scope, directory)
			operation.Unlock()
			if err == nil {
				_ = engine.Store.Remove("short_chat_cleanup", key)
				continue
			}
			slog.Warn("failed to remove short-chat workspace files", "agent", chatID, "error", err)
		default:
			// A code invocation is still using this workspace.
		}
		// A completed branch can cancel cleanup while the owner is busy.
		// Patch only an existing entry, never recreate one from the snapshot.
		_ = engine.Store.Patch("short_chat_cleanup", key, map[string]any{"retryAt": time.Now().UTC().Add(time.Minute)})
	}
}

func (engine *Engine) removeShortChatDirectory(ctx context.Context, memberID, account, scope, directory string) error {
	ctx, cancel := context.WithTimeout(ctx, 20*time.Second)
	defer cancel()
	connection, _, err := engine.dialShortChatVM(ctx, memberID, account)
	if err != nil {
		return err
	}
	defer connection.Close()

	return remote.RemoveShortChatDirectory(ctx, connection, scope, directory)
}
