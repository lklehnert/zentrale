package agent

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

type codexExecutorExit struct {
	cause error
}

func (failure *codexExecutorExit) Error() string {
	if failure.cause != nil {
		return fmt.Sprintf("Codex workspace stream ended: %v", failure.cause)
	}
	return "Codex workspace stream ended unexpectedly"
}

func (failure *codexExecutorExit) Unwrap() error { return failure.cause }

// A stop, trust prompt, policy rejection or enforced quota requires action
// outside the retry loop. Transport, provider and runtime failures do not.
func requiresIntervention(err error) bool {
	var trust *remote.HostKeyError
	var exit *codexExecutorExit
	var status interface{ ExitStatus() int }
	return errors.Is(err, context.Canceled) || errors.Is(err, errOpaqueUsage) ||
		providers.IsCyberPolicyError(err) || errors.As(err, &trust) ||
		(errors.As(err, &exit) && errors.As(exit, &status) && status.ExitStatus() == 80 &&
			strings.Contains(exit.Error(), "ZENTRALE_VM_CPU_LIMIT "))
}

// Called with configMu held. Close the receipts that may have reached Codex and
// save the continuation in one write. Inputs still awaiting dispatch can be
// sent as originally entered. Commands are never replayed by the harness.
func (engine *Engine) settleInterruptedCodexInputs(agentID string, recover bool, attempt int) (time.Duration, error) {
	var record domain.Agent
	activeGoal := false
	if recover {
		if err := engine.Store.Load("agent", agentID, &record); err != nil {
			return 0, err
		}
		goal, err := engine.CurrentGoal(agentID)
		if err != nil {
			return 0, err
		}
		activeGoal = goal != nil && goal.Status == "active"
		// Use the same runnable conversations as startup recovery. Temporary
		// sockets never enter the agent lifecycle or create recovery inputs.
		recover = record.Role == "main" && record.ParentID == "" && (goal == nil || goal.Status != "paused" && goal.Status != "blocked")
		if record.ChatOwnerID != "" {
			recover = recover && engine.activeChatOwner(record) == nil
		} else {
			recover = recover && record.ProjectID != "" && engine.projectEnvironmentAvailable(record.ProjectID) == nil
		}
	}
	inputs, err := engine.Store.AgentInputs(agentID)
	if err != nil {
		return 0, err
	}
	var writes []datastore.ResourceWrite
	awaitingDispatch, interrupted := false, false
	for _, input := range inputs {
		if input.Status != "active" {
			continue
		}
		if input.AwaitingCodex {
			awaitingDispatch = true
			continue
		}
		input.Status = "cancelled"
		interrupted = true
		writes = append(writes, agentInputWrite(agentID, input))
	}
	var delay time.Duration
	if recover {
		var continuation bool
		continuation, delay = recoveryPlan(attempt, awaitingDispatch, interrupted, activeGoal)
		if continuation {
			writes = append(writes, continuationInputWrite(record))
		}
	}
	if len(writes) != 0 {
		if err := engine.Store.SaveResources(writes); err != nil {
			return 0, err
		}
		engine.Emit("input", agentID, nil)
	}
	return delay, nil
}
