package agent

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/domain"
)

type codexGoal struct {
	Objective string
	Status    string
	CreatedAt int64
}

const codexGoalIDPrefix = "codex-goal:"

func codexGoalPrefix(threadID string) string { return codexGoalIDPrefix + threadID + ":" }

func (goal codexGoal) id(threadID string) string {
	digest := sha256.Sum256([]byte(goal.Objective))
	return fmt.Sprintf("%s%d:%x", codexGoalPrefix(threadID), goal.CreatedAt, digest[:8])
}

// Apply UI actions while the saved thread is unloaded. Activating a goal on
// a live idle thread can start a native turn before the next input is sent.
func (engine *Engine) syncCodexGoalAction(ctx context.Context, client *codexproxy.Client, agentID, providerID string) error {
	local, err := engine.CurrentGoal(agentID)
	if err != nil || local == nil || (!local.CodexResumeRequested && local.Status != "cancelled") {
		return err
	}
	thread, err := engine.Store.CodexThread(agentID)
	if errors.Is(err, sql.ErrNoRows) {
		return nil
	}
	if err != nil {
		return err
	}
	if thread.ProviderID != providerID || !strings.HasPrefix(local.ID, codexGoalPrefix(thread.ThreadID)) {
		return nil
	}

	params := map[string]string{"threadId": thread.ThreadID}
	var native struct{ Goal *codexGoal }
	if err := client.Call(ctx, "thread/goal/get", params, &native); err != nil {
		return err
	}
	if native.Goal == nil || native.Goal.id(thread.ThreadID) != local.ID {
		return nil
	}
	if local.Status == "cancelled" {
		return client.Call(ctx, "thread/goal/clear", params, nil)
	}
	if native.Goal.Status == "paused" || native.Goal.Status == "blocked" {
		params["status"], params["origin"] = "active", "automatic"
		return client.Call(ctx, "thread/goal/set", params, nil)
	}
	return nil
}

func (turn *codexTurnProjection) projectGoal(native codexGoal) error {
	if turn.goal == native {
		return nil
	}
	turn.goal = native
	engine, agentID := turn.engine, turn.record.ID
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	engine.mu.Lock()
	stopped := engine.stopRequested[agentID]
	engine.mu.Unlock()
	if stopped {
		return nil
	}
	goal, err := engine.CurrentGoal(agentID)
	if err != nil {
		return err
	}
	id := native.id(turn.threadID)
	if goal == nil || goal.ID != id {
		goal = &domain.Goal{
			ID: id, AgentID: agentID, Origin: "agent",
			CreatedAt: time.Unix(native.CreatedAt, 0).UTC(), SourceInputIDs: turn.inputIDs,
		}
	} else if goal.Status == "cancelled" ||
		(goal.Status == native.Status && goal.Objective == native.Objective && !goal.CodexResumeRequested) {
		return nil
	}
	goal.Objective, goal.Status, goal.Reason = native.Objective, native.Status, ""
	goal.CodexResumeRequested = false
	goal.Revision++
	goal.UpdatedAt = time.Now().UTC()
	if err := engine.Store.SaveResources(goalWrites(*goal)); err != nil {
		return err
	}
	engine.Emit("goal", agentID, goal)
	return nil
}
