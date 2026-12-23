package agent

import (
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

type codexExecutorExit struct {
	cause  error
	uptime time.Duration
}

func (failure *codexExecutorExit) Error() string {
	if failure.cause != nil {
		return fmt.Sprintf("Codex workspace stream ended: %v", failure.cause)
	}
	return "Codex workspace stream ended unexpectedly"
}

func (failure *codexExecutorExit) Unwrap() error { return failure.cause }

// Only the managed executor's exit receipt can identify a lost VM. An
// ordinary tool command may print the same text or exit with the same code.
func (failure *codexExecutorExit) interruptedVM() bool {
	var command *remote.CommandError
	if errors.As(failure.cause, &command) && remote.ParseVMInvocationFailure(command.Output, command) != nil {
		return true
	}
	var daemon *remote.DaemonExitError
	return errors.As(failure.cause, &daemon) && remote.ParseVMInvocationFailure(daemon.Diagnostic, daemon) != nil
}

func recoverableCodexFailure(err error) bool {
	var trust *remote.HostKeyError
	if providers.IsCyberPolicyError(err) || errors.As(err, &trust) {
		return false
	}
	var workspaceExit *codexExecutorExit
	var exit interface{ ExitStatus() int }
	if errors.As(err, &workspaceExit) {
		// A deliberate CPU stop must never cycle the guest through recovery.
		if errors.As(workspaceExit.cause, &exit) && exit.ExitStatus() == 80 && strings.Contains(workspaceExit.Error(), "ZENTRALE_VM_CPU_LIMIT ") {
			return false
		}
		// A missing or non-executable binary needs an administrator.
		return !errors.As(workspaceExit.cause, &exit) || exit.ExitStatus() != 126 && exit.ExitStatus() != 127
	}
	var interrupted *remote.VMInvocationInterrupted
	var daemon *remote.DaemonError
	return errors.Is(err, codexproxy.ErrAppServerClosed) || errors.Is(err, codexproxy.ErrWorkerUnavailable) || errors.As(err, &interrupted) ||
		errors.As(err, &daemon) && daemon.Message == "daemon generation changed; previous work must not be replayed"
}

type codexRecovery struct{ attempts int }

func (r *codexRecovery) reset() { r.attempts = 0 }

// Keep the three quick retries for session failures. A confirmed VM loss
// gets a longer, bounded backoff so the supervisor can come back online.
// Count all failures against one budget, even if the failure type changes.
func (r *codexRecovery) next(err error) (time.Duration, bool) {
	delays := []time.Duration{0, time.Second, 2 * time.Second}
	var exit *codexExecutorExit
	var interrupted *remote.VMInvocationInterrupted
	if (errors.As(err, &exit) && exit.interruptedVM()) || errors.As(err, &interrupted) || errors.Is(err, codexproxy.ErrWorkerUnavailable) {
		// A long tool-heavy turn can outlive several independent outages.
		// Time waiting for a replacement workspace does not count as uptime.
		if exit != nil && exit.uptime >= 5*time.Minute {
			r.reset()
		}
		delays = []time.Duration{0, 5 * time.Second, 10 * time.Second, 30 * time.Second, 90 * time.Second, 5 * time.Minute}
	}
	if r.attempts >= len(delays) {
		return 0, false
	}
	delay := delays[r.attempts]
	r.attempts++
	return delay, true
}

// Called with configMu held. Close the receipts that may have reached Codex and
// save the continuation in one write. Inputs still awaiting dispatch can be
// sent as originally entered. Commands are never replayed by the harness.
func (engine *Engine) settleInterruptedCodexInputs(agentID string, recover bool) (bool, error) {
	var record domain.Agent
	activeGoal := false
	if recover {
		if err := engine.Store.Load("agent", agentID, &record); err != nil {
			return false, err
		}
		goal, err := engine.CurrentGoal(agentID)
		if err != nil {
			return false, err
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
		return false, err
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
	recover = recover && (awaitingDispatch || interrupted || activeGoal)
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
