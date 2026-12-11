package agent

import (
	"errors"
	"fmt"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

type codexExecutorExit struct{ cause error }

func (failure *codexExecutorExit) Error() string {
	if failure.cause != nil {
		return fmt.Sprintf("Codex workspace stream ended: %v", failure.cause)
	}
	return "Codex workspace stream ended unexpectedly"
}

func (failure *codexExecutorExit) recoverable() bool {
	var exit interface{ ExitStatus() int }
	if errors.As(failure.cause, &exit) {
		// A missing or non-executable binary needs an administrator.
		return exit.ExitStatus() != 126 && exit.ExitStatus() != 127
	}
	return true
}

// Called with configMu held. Close the receipts that may have reached Codex and
// save the continuation in one write. Inputs still awaiting dispatch can be
// sent as originally entered. Commands are never replayed by the harness.
func (engine *Engine) settleInterruptedCodexInputs(agentID string, recover bool) (bool, error) {
	var record domain.Agent
	if recover {
		if err := engine.Store.Load("agent", agentID, &record); err != nil {
			return false, err
		}
		goal, err := engine.CurrentGoal(agentID)
		if err != nil {
			return false, err
		}
		recover = (goal == nil || goal.Status != "paused" && goal.Status != "blocked") &&
			engine.projectEnvironmentAvailable(record.ProjectID) == nil
	}
	inputs, err := engine.Store.AgentInputs(agentID)
	if err != nil {
		return false, err
	}
	var writes []datastore.ResourceWrite
	awaitingDispatch := false
	for _, input := range inputs {
		if input.Status != "active" {
			continue
		}
		if input.AwaitingCodex {
			awaitingDispatch = true
			continue
		}
		input.Status = "cancelled"
		writes = append(writes, agentInputWrite(agentID, input))
	}
	if recover && !awaitingDispatch {
		writes = append(writes, continuationInputWrite(record))
	}
	if len(writes) != 0 {
		if err := engine.Store.SaveResources(writes); err != nil {
			return false, err
		}
		engine.Emit("input", agentID, nil)
	}
	return recover, nil
}
