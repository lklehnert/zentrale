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

// Keep the native goal dormant until the explicit turn owns the thread.
// Otherwise thread/resume and turn/start can each start a provider request.
func (turn *codexTurnProjection) syncCodexGoalAction(ctx context.Context, client *codexproxy.Client, providerID string) error {
	engine, agentID := turn.engine, turn.record.ID
	local, err := engine.CurrentGoal(agentID)
	if err != nil || local == nil || (local.Status != "active" && local.Status != "cancelled") {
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
	if native.Goal.Status != "active" && !resumeNativeGoal(native.Goal.Status, local.CodexResumeRequested) {
		return nil // Let the thread report a completed or blocked goal.
	}
	// thread/resume echoes the pre-start state. It is not a request from
	// the user to pause the durable goal.
	turn.goal = *native.Goal
	if native.Goal.Status == "active" {
		turn.goal.Status = "paused"
		params["status"], params["origin"] = "paused", "automatic"
		return client.Call(ctx, "thread/goal/set", params, nil)
	}
	return nil
}

func resumeNativeGoal(status string, requested bool) bool {
	return status == "paused" || status == "blocked" && requested
}

// Invoked after turn/start. Both resumed and replacement threads take their
// objective from the same durable record.
func (turn *codexTurnProjection) restoreThreadGoal(ctx context.Context) error {
	local, err := turn.engine.CurrentGoal(turn.record.ID)
	if err != nil || local == nil || local.Status != "active" ||
		!strings.HasPrefix(local.ID, codexGoalIDPrefix) {
		return err
	}
	params := map[string]string{"threadId": turn.threadID}
	var native struct{ Goal *codexGoal }
	if err := turn.client.Call(ctx, "thread/goal/get", params, &native); err != nil {
		return err
	}
	// An existing goal in this thread takes precedence, including a goal
	// already created before a previous session stopped saving its state.
	if native.Goal == nil || (native.Goal.id(turn.threadID) == local.ID &&
		resumeNativeGoal(native.Goal.Status, local.CodexResumeRequested)) {
		if native.Goal == nil {
			params["objective"] = local.Objective
		}
		params["status"], params["origin"] = "active", "automatic"
		if err := turn.client.Call(ctx, "thread/goal/set", params, &native); err != nil {
			return err
		}
	}
	if native.Goal == nil {
		return errors.New("Codex did not return the restored goal")
	}
	return turn.projectGoal(*native.Goal)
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
		sources := turn.inputIDs
		if goal != nil && goal.Status == "active" && goal.Objective == native.Objective {
			sources = goal.SourceInputIDs
		}
		goal = &domain.Goal{
			ID: id, AgentID: agentID, Origin: "agent",
			CreatedAt: time.Unix(native.CreatedAt, 0).UTC(), SourceInputIDs: sources,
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
