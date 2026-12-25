package agent

/*
#include "libzentrale_engine.h"
#include <stdint.h>
char *zentrale_goal(_GoString_,_GoString_,_GoString_,_GoString_);
char *zentrale_goal_id(_GoString_, int64_t, _GoString_);
void zentrale_free(char *);
*/
import "C"

import (
	"database/sql"
	"encoding/json"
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

func (goal codexGoal) id(threadID string) string {
	body := C.zentrale_goal_id(threadID, C.int64_t(goal.CreatedAt), goal.Objective)
	defer C.zentrale_free(body)
	return C.GoString(body)
}

// Call under configMu. The caller commits the returned record and its
// history with the corresponding inbox, worker and job changes.
func changeGoal(goal *domain.Goal, event string, arg any) (*domain.Goal, error) {
	body := C.zentrale_goal(JSON(goal), event, JSON(arg), time.Now().UTC().Format(time.RFC3339Nano))
	if body == nil {
		return nil, nil
	}
	defer C.zentrale_free(body)
	data := C.GoString(body)
	if len(data) == 0 || data[0] != '{' {
		return nil, errors.New(data)
	}
	var next domain.Goal
	if err := json.Unmarshal([]byte(data), &next); err != nil {
		return nil, err
	}
	return &next, nil
}

func (engine *Engine) goalInputWrites(agentID string, inputIDs []string) ([]datastore.ResourceWrite, error) {
	current, err := engine.CurrentGoal(agentID)
	if err != nil || current == nil {
		return nil, err
	}
	next, err := changeGoal(current, "input", inputIDs)
	if err != nil || next == nil {
		return nil, err
	}
	return goalWrites(*next), nil
}

// User-only cancellation preserves the goal and all evidence for inspection.
func (engine *Engine) CancelGoal(agentID, goalID string) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	goal, err := engine.CurrentGoal(agentID)
	if err != nil {
		return err
	}

	if goal == nil || goalID == "" {
		return errors.New("goal changed; reload before acting")
	}
	goal, err = changeGoal(goal, "cancel", map[string]any{"expected": goalID, "running": engine.AgentWorkerActive(agentID)})
	if err != nil || goal == nil {
		return err
	}
	writes := goalWrites(*goal)
	var record domain.Agent
	if err := engine.Store.Load("agent", agentID, &record); err != nil {
		return err
	}

	record.Status, record.Error = "stopped", ""
	writes = append(writes,
		datastore.ResourceWrite{Kind: "agent", ID: agentID, Parent: record.ProjectID, Value: record},
		agentStopWrite(agentID, true),
	)

	inputs, err := engine.Store.AgentInputs(agentID)
	if err != nil {
		return err
	}

	writes = append(writes, inputChanges(agentID, inputs, cancelGoalInputs)...)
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
