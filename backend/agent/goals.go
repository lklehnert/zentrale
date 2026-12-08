package agent

import (
	"database/sql"
	"errors"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

func (engine *Engine) CurrentGoal(agentID string) (*domain.Goal, error) {
	var goal domain.Goal
	if err := engine.Store.Load("goal", agentID, &goal); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return nil, nil
		}

		return nil, err
	}

	return &goal, nil
}

func goalWrites(goal domain.Goal) []datastore.ResourceWrite {
	return []datastore.ResourceWrite{
		{Kind: "goal", ID: goal.AgentID, Parent: goal.AgentID, Value: goal},
		{Kind: "goal_history", ID: goal.ID, Parent: goal.AgentID, Value: goal},
	}
}

// Called at the same safe boundary that admits steering into model history.
func (engine *Engine) goalInputWrites(agentID string, inputIDs []string) ([]datastore.ResourceWrite, error) {
	goal, err := engine.CurrentGoal(agentID)
	if err != nil || goal == nil || goal.Status != "active" {
		return nil, err
	}

	known := map[string]bool{}
	for _, id := range goal.SourceInputIDs {
		known[id] = true
	}

	for _, id := range inputIDs {
		if !known[id] {
			goal.SourceInputIDs = append(goal.SourceInputIDs, id)
		}
	}

	goal.RequestedStatus, goal.RequestReason, goal.RequestedBlocker = "", "", ""
	goal.Blocker, goal.BlockedAttempts = "", 0
	goal.Revision++
	goal.UpdatedAt = time.Now().UTC()

	return goalWrites(*goal), nil
}

func (engine *Engine) resumeGoalWrites(agentID string) ([]datastore.ResourceWrite, error) {
	goal, err := engine.CurrentGoal(agentID)
	if err != nil || goal == nil || goal.Status != "paused" && goal.Status != "blocked" {
		return nil, err
	}

	goal.Status = "active"
	goal.RequestedStatus, goal.RequestReason, goal.RequestedBlocker = "", "", ""
	goal.Blocker, goal.BlockedAttempts = "", 0
	goal.Revision++
	goal.UpdatedAt = time.Now().UTC()

	return goalWrites(*goal), nil
}

// User-only cancellation preserves the goal and all evidence for inspection.
func (engine *Engine) CancelGoal(agentID, goalID string) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	goal, err := engine.CurrentGoal(agentID)
	if err != nil {
		return err
	}

	if goal == nil || goal.ID != goalID {
		return errors.New("goal changed; reload before cancelling it")
	}

	if goal.Status == "cancelled" {
		return nil
	}

	if goal.Status == "complete" {
		return errors.New("a completed goal cannot be cancelled")
	}

	engine.mu.Lock()
	running := engine.running[agentID] != nil
	engine.mu.Unlock()

	if running {
		return errors.New("pause the agent before cancelling its goal")
	}

	goal.Status, goal.Reason = "cancelled", "Cancelled by the user"
	goal.RequestedStatus, goal.RequestReason, goal.RequestedBlocker = "", "", ""
	goal.Revision++
	goal.UpdatedAt = time.Now().UTC()
	writes := goalWrites(*goal)
	var record domain.Agent
	if err := engine.Store.Load("agent", agentID, &record); err != nil {
		return err
	}

	record.Status, record.Error = "stopped", ""
	writes = append(writes,
		datastore.ResourceWrite{Kind: "agent", ID: agentID, Parent: record.ProjectID, Value: record},
		datastore.ResourceWrite{
			Kind:   "agent_stop",
			ID:     agentID,
			Parent: agentID,
			Value: agentStopRecord{
				AgentID:   agentID,
				Requested: true,
			},
		},
	)

	inputs, err := engine.Store.AgentInputs(agentID)
	if err != nil {
		return err
	}

	for _, input := range inputs {
		if input.Status == "active" || input.Status == "blocked" || input.Status == "paused" {
			input.Status = "cancelled"
			writes = append(writes, datastore.ResourceWrite{
				Kind:   "agent_input",
				ID:     input.ID,
				Parent: agentID,
				Value:  input,
			})
		}
	}

	if err := engine.Store.SaveResources(writes); err != nil {
		return err
	}

	engine.mu.Lock()
	engine.stopRequested[agentID] = true
	engine.mu.Unlock()
	engine.setRunState(agentID, "stopped", nil)
	engine.Emit("agent", agentID, record)
	engine.Emit("goal", agentID, goal)
	engine.Emit("input", agentID, nil)

	return nil
}
