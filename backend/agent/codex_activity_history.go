package agent

import (
	"context"
	"log/slog"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/domain"
)

// RestoreCodexActivities fills the transcript before its first page is read,
// so the existing history cursors include the recovered steps.
func (engine *Engine) RestoreCodexActivities(ctx context.Context, agentID string) {
	thread, err := engine.Store.CodexThread(agentID)
	if err != nil || thread.ActivityImported {
		return
	}
	ctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	unlock, err := engine.codexActivityImports.LockContext(ctx, agentID)
	if err != nil {
		return
	}
	defer unlock()
	thread, err = engine.Store.CodexThread(agentID)
	if err != nil || thread.ActivityImported {
		return
	}
	if err := engine.importCodexActivities(ctx, agentID, thread.ThreadID); err != nil {
		slog.Warn("restore Codex tool activity", "agent", agentID, "error", err)
	}
}

func (engine *Engine) importCodexActivities(ctx context.Context, agentID, threadID string) error {
	client, err := codexproxy.StartHistory(ctx, engine.Store.CodexChatDirectory(agentID))
	if err != nil {
		return err
	}
	defer client.Close()

	var messages []domain.Message
	params := map[string]any{"threadId": threadID, "sortDirection": "asc", "limit": 50}
	for {
		var page struct {
			Data []struct {
				TurnID        string
				StartedAtMs   int64
				CompletedAtMs int64
				Item          codexTurnItem
			}
			NextCursor string
		}
		if err := client.Call(ctx, "thread/items/list", params, &page); err != nil {
			return err
		}
		for _, entry := range page.Data {
			at := entry.StartedAtMs
			if at == 0 {
				at = entry.CompletedAtMs
			}
			if at == 0 || entry.Item.ID == "" || entry.TurnID == "" || entry.Item.Status == "inProgress" {
				continue
			}
			activity := entry.Item.activity()
			if activity.name != "" {
				messages = append(messages, activity.message(
					agentID, codexActivityID(entry.TurnID, entry.Item.ID), time.UnixMilli(at).UTC(), true,
				))
			}
		}
		if page.NextCursor == "" {
			return engine.Store.ImportCodexActivities(ctx, agentID, threadID, messages)
		}
		params["cursor"] = page.NextCursor
	}
}
