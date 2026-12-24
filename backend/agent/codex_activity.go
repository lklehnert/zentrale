package agent

/*
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
char *zentrale_activity(_GoString_,_GoString_,_GoString_,bool);
void zentrale_free(char *);
*/
import "C"

import (
	"encoding/json"
	"log/slog"
	"slices"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

// Only routing, not transcript formatting, needs these fields in Go.
type codexTurnItem struct {
	ID, Type, Text, Phase, Status, Tool string
	raw                                 string
}

func (item *codexTurnItem) UnmarshalJSON(data []byte) error {
	type fields codexTurnItem
	if err := json.Unmarshal(data, (*fields)(item)); err != nil {
		return err
	}
	if item.Type != "agentMessage" && item.Type != "reasoning" {
		item.raw = string(data)
	}
	return nil
}

func (item codexTurnItem) message(agent, id string, at time.Time, done bool) (domain.Message, bool) {
	var msg domain.Message
	body := C.zentrale_activity(item.raw, agent, id, C.bool(done))
	if body == nil {
		return msg, false
	}
	defer C.zentrale_free(body)
	if err := json.Unmarshal([]byte(C.GoString(body)), &msg); err != nil {
		return msg, false
	}
	msg.Role, msg.ID, msg.CallID, msg.AgentID, msg.CreatedAt = "tool", id, id, agent, at
	return msg, true
}

func codexActivityID(turnID, itemID string) string {
	return "codex-item:" + turnID + ":" + itemID
}

func (turn *codexTurnProjection) hasCodexTool(name string) bool {
	// Older threads can still have the original dynamic delivery tool.
	return turn.record.ChatOwnerID != "" && name == domain.DeliverFileTool ||
		slices.ContainsFunc(turn.tools, func(tool providers.Tool) bool { return tool.Name == name })
}

func (turn *codexTurnProjection) projectActivity(turnID string, item codexTurnItem, completed bool) {
	if item.ID == "" || item.Type == "dynamicToolCall" &&
		!turn.hasCodexTool(item.Tool) {
		return
	}
	pending, started := turn.activeTools[item.ID]
	if started && !completed {
		return
	}
	at := time.Now().UTC()
	if started {
		at = pending.CreatedAt
	}
	id := codexActivityID(turnID, item.ID)
	if turnID == "" {
		id = "codex-tool:" + turn.threadID + ":" + item.ID
	}
	if started {
		id = pending.ID
	}
	message, ok := item.message(turn.record.ID, id, at, completed)
	if !ok {
		return
	}
	if completed {
		delete(turn.activeTools, item.ID)
	} else {
		if turn.activeTools == nil {
			turn.activeTools = make(map[string]domain.Message)
		}
		turn.activeTools[item.ID] = message
	}
	turn.persistActivity(message)
}

func (turn *codexTurnProjection) finishActivities() {
	for _, message := range turn.activeTools {
		message.Content = `{"status":"interrupted"}`
		turn.persistActivity(message)
	}
}

func (turn *codexTurnProjection) persistActivity(message domain.Message) {
	if err := turn.engine.persistMessage(message); err != nil {
		slog.Warn("persist Codex tool activity", "agent", turn.record.ID, "tool", message.ToolName, "error", err)
	}
}
