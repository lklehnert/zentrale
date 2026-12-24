package agent

import (
	"context"
	"errors"
	"log/slog"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func (engine *Engine) CreateProjectTaskFor(
	userID, projectID, name string,
	mainChoice domain.ModelChoice,
	options ProjectTaskOptions,
) (domain.Agent, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	if err := engine.projectEnvironmentAvailable(projectID); err != nil {
		return domain.Agent{}, err
	}
	if strings.TrimSpace(name) == "" {
		return domain.Agent{}, errors.New("agent name is required")
	}

	var project domain.Project
	if err := engine.Store.Load("project", projectID, &project); err != nil {
		return domain.Agent{}, err
	}
	allowPrivateDefault := userID == "" || userID == project.Owner()
	if !allowPrivateDefault && mainChoice.ProviderID != "" {
		owner, err := engine.providerOwner(mainChoice.ProviderID)
		if err != nil {
			return domain.Agent{}, err
		}
		if owner != "" {
			found, err := engine.Store.ProjectHasModel(projectID, mainChoice.ProviderID, mainChoice.ModelID)
			if err != nil || !found {
				return domain.Agent{}, errors.New("private model is not configured in this project")
			}
		}
	}

	mainChoice, err := engine.resolveScopedChoiceWithDefaults(ProjectModels, project.Owner(), mainChoice, "main", allowPrivateDefault)
	if err != nil {
		return domain.Agent{}, err
	}
	record := domain.Agent{
		ID:             NewID(),
		ProjectID:      projectID,
		Name:           name,
		Role:           "main",
		Status:         "idle",
		ProviderID:     mainChoice.ProviderID,
		ModelID:        mainChoice.ModelID,
		ReasoningLevel: mainChoice.ReasoningLevel,
	}
	record.TaskSources = options.TaskSources
	if options.SeparateWorktree {
		record.TaskWorktreeID = record.ID
	}
	return record, engine.saveAgent(record)
}

// Prompt accepts input durably before any network or sandbox preparation.
func (engine *Engine) Prompt(agentID, text string) error {
	return engine.PromptContext(engine.ctx, agentID, text)
}

func (engine *Engine) PromptContext(ctx context.Context, agentID, text string) error {
	_, err := engine.SubmitInput(agentID, NewID(), text, "steer")
	return err
}

// NotifyAgent delivers a harness event without adding it to the user's instruction
// history. Notifications wake an idle agent just like fresh user input does.
func (engine *Engine) NotifyAgent(agentID, text string) error {
	if engine.ctx.Err() != nil {
		return engine.ctx.Err()
	}

	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	var agentRecord domain.Agent
	if err := engine.Store.Load("agent", agentID, &agentRecord); err != nil {
		return err
	}

	if agentRecord.Role == "approver" {
		return errors.New("send instructions to the main agent")
	}

	if err := engine.persistMessage(domain.Message{
		ID: NewID(), AgentID: agentID, Role: "event", Content: text, CreatedAt: time.Now().UTC(),
	}); err != nil {
		return err
	}

	return engine.wakeNotPaused(agentRecord)
}

// Caller holds configMu. Persisted notifications/answers must not undo a user
// pause; they remain in history and will be seen after an explicit resume.
func (engine *Engine) wakeNotPaused(agentRecord domain.Agent) error {
	agentID := agentRecord.ID
	engine.mu.Lock()
	stopped := engine.stopRequested[agentID]
	engine.mu.Unlock()

	if stopped || engine.awaitsPolicyClarification(agentID, agentRecord.Status) {
		return nil
	}

	goal, err := engine.CurrentGoal(agentID)
	if err != nil {
		return err
	}

	if goal != nil && (goal.Status == "paused" || goal.Status == "blocked") {
		return nil
	}

	return engine.startOrWakeAgent(agentRecord)
}

func (engine *Engine) startOrWakeAgent(agentRecord domain.Agent) error {
	if agentRecord.Role != "main" || agentRecord.ParentID != "" {
		return errors.New("this agent is retained as chat history")
	}
	agentID := agentRecord.ID
	if engine.agentRemoving(agentID) {
		return errAgentRemoving
	}
	engine.mu.Lock()
	if err := engine.ctx.Err(); err != nil {
		engine.mu.Unlock()
		return err
	}

	if engine.projectMaintenance[agentRecord.ProjectID].Active {
		engine.mu.Unlock()
		return errProjectOperationActive
	}
	if engine.movingProjects[agentRecord.ProjectID] {
		engine.mu.Unlock()
		return errors.New("this project is moving; wait for the move to finish")
	}
	engine.inputRevisions[agentID]++
	if engine.running[agentID] != nil {
		engine.mu.Unlock()
		return nil
	}

	workerContext, cancel := context.WithCancel(engine.ctx)
	engine.running[agentID] = cancel
	engine.workers.Add(1)
	engine.mu.Unlock()
	if err := engine.beginAgentRun(agentID); err != nil {
		engine.removeWorker(agentID)
		cancel()
		engine.workers.Done()

		return err
	}

	go engine.runAgent(workerContext, agentID, cancel)

	return nil
}

func (engine *Engine) beginAgentRun(agentID string) error {
	state := domain.AgentRunState{AgentID: agentID, Phase: "accepted"}
	_, err := engine.writeAgentRun("running", "", state, true)
	return err
}

// AgentWorkerActive reports the local worker which can continue consuming this
// conversation, even if a retiring version has written an interruption marker.
func (engine *Engine) AgentWorkerActive(agentID string) bool {
	engine.mu.Lock()
	defer engine.mu.Unlock()
	return engine.ctx.Err() == nil && engine.running[agentID] != nil
}

func (engine *Engine) writeAgentRun(status, failure string, state domain.AgentRunState, begin bool) (bool, error) {
	applied, err := engine.Store.WriteAgentRun(engine.runOwner, status, failure, state, begin)
	if applied {
		engine.Emit("agent", state.AgentID, nil)
		engine.Emit("agent_run", state.AgentID, state)
	}
	return applied, err
}

func (engine *Engine) removeWorker(agentID string) {
	engine.mu.Lock()
	defer engine.mu.Unlock()

	delete(engine.running, agentID)
	if engine.agentRemoving(agentID) {
		engine.wakeDeletionCleanup()
	}
}

func (engine *Engine) runAgent(ctx context.Context, agentID string, cancel context.CancelFunc) {
	defer engine.workers.Done()
	defer cancel()

	// One inbox stays live through setup, execution and retry waits.
	wake := make(chan struct{}, 1)
	engine.codexSteerWake.Store(agentID, wake)
	attempt := 0
	reset := func() { attempt = 0 }
	for {
		processedRevision, runError := engine.codexLoop(ctx, agentID, wake, reset)

		engine.configMu.Lock()

		if cancelled := ctx.Err(); cancelled != nil && !providers.IsCyberPolicyError(runError) {
			runError = cancelled
		}

		engine.mu.Lock()
		hasNewInput := engine.inputRevisions[agentID] > processedRevision
		engine.mu.Unlock()

		if runError == nil {
			reset()
		}
		if runError != nil {
			recover := ctx.Err() == nil && !engine.agentRemoving(agentID) && !requiresIntervention(runError)
			delay, err := engine.settleInterruptedCodexInputs(agentID, recover, attempt)
			if err != nil {
				runError = errors.Join(runError, err)
			} else if delay > 0 {
				attempt++
				phase := "retrying_turn"
				if waitingForPool(runError) {
					phase = "waiting_pool"
				}
				engine.setRunState(agentID, phase, nil)
				engine.configMu.Unlock()
				engine.releaseConnection(agentID)
				select {
				case <-ctx.Done():
				case <-wake:
					reset()
					continue
				case <-engine.retryWait(delay):
					continue
				}
				engine.configMu.Lock()
				runError = ctx.Err()
			}
		}

		if runError == nil && hasNewInput && ctx.Err() == nil {
			engine.configMu.Unlock()
			continue
		}

		// A policy rejection waits for a new instruction. One accepted during the
		// failed run is delivered before the next run's first request, so that run
		// continues new work instead of replaying the rejected request. Without
		// such an instruction the rejection stays parked.
		clarified := !providers.IsCyberPolicyError(runError) || engine.deliverableInput(agentID)

		if runError == nil && ctx.Err() == nil {
			if next, err := engine.deliverInputs(agentID); err != nil {
				runError = err
			} else if next {
				engine.configMu.Unlock()
				continue
			}
		}

		if runError != nil && engine.ctx.Err() == nil {
			status := "blocked"

			if errors.Is(runError, context.Canceled) {
				status = "paused"
			}

			_ = engine.setInputStatus(agentID, status, "active", "pending")
		}

		// Keep the running pin while remote teardown runs, but let unrelated
		// configuration and lifecycle requests continue in the meantime.
		engine.configMu.Unlock()
		engine.releaseConnection(agentID)
		engine.configMu.Lock()
		engine.codexSteerWake.Delete(agentID)
		engine.removeWorker(agentID)
		finished := engine.finishAgent(agentID, runError)
		engine.mu.Lock()
		restart := engine.inputRevisions[agentID] > processedRevision && !engine.stopRequested[agentID] && engine.ctx.Err() == nil
		engine.mu.Unlock()

		if finished && restart && clarified {
			var record domain.Agent
			if engine.Store.Load("agent", agentID, &record) == nil {
				_ = engine.resumeBlockedInputs(record, false)
				_ = engine.startOrWakeAgent(record)
			}
		}

		engine.configMu.Unlock()
		engine.cleanupVenvsIfIdle(agentID)
		engine.scheduleVMIdleCheck(agentID)

		return
	}
}

func (engine *Engine) finishAgent(agentID string, runError error) bool {
	status, failure := "idle", ""

	if runError != nil {
		status, failure = "error", runError.Error()

		if errors.Is(runError, context.Canceled) {
			status, failure = "stopped", ""
		}

	}

	// Process cancellation is not a user stop. Retain a restart marker even
	// for a run that has already consumed its input.
	engine.mu.Lock()
	explicitStop := engine.stopRequested[agentID]
	engine.mu.Unlock()
	if engine.ctx.Err() != nil && runError != nil && !explicitStop &&
		!providers.IsCyberPolicyError(runError) {
		status, failure = "interrupted", ""
		runError = nil
	}

	applied, err := engine.writeAgentRun(status, failure, agentRunState(agentID, status, runError), false)
	if err != nil {
		slog.Error("persist agent completion", "agent", agentID, "error", err)
	}
	return applied
}

func (engine *Engine) Stop(agentID string) error {
	engine.configMu.Lock()
	writes := []datastore.ResourceWrite{
		agentStopWrite(agentID, true),
	}

	goal, err := engine.CurrentGoal(agentID)
	if err != nil {
		engine.configMu.Unlock()
		return err
	}

	if goal != nil && goal.Status == "active" {
		goal.Status, goal.Reason = "paused", "Paused by the user"
		goal.RequestedStatus, goal.RequestReason, goal.RequestedBlocker = "", "", ""
		goal.Revision++
		goal.UpdatedAt = time.Now().UTC()
		writes = append(writes, goalWrites(*goal)...)
	}

	engine.mu.Lock()
	workerRunning := engine.running[agentID] != nil
	for _, running := range engine.jobs {
		running.mu.Lock()
		job := running.job
		running.mu.Unlock()
		if job.AgentID == agentID {
			writes = append(writes, jobStopWrite(job))
		}
	}
	engine.mu.Unlock()

	if !workerRunning {
		var record domain.Agent
		if engine.Store.Load("agent", agentID, &record) == nil {
			record.Status, record.Error = "stopped", ""
			writes = append(writes, datastore.ResourceWrite{
				Kind:   "agent",
				ID:     agentID,
				Parent: record.ProjectID,
				Value:  record,
			})
		}
	}

	if err := engine.Store.SaveResources(writes); err != nil {
		engine.configMu.Unlock()
		return err
	}

	engine.mu.Lock()
	engine.stopRequested[agentID] = true

	if cancel := engine.running[agentID]; cancel != nil {
		cancel()
	}

	for _, job := range engine.jobs {
		job.mu.Lock()
		ownsJob := job.job.AgentID == agentID
		job.mu.Unlock()

		if ownsJob {
			job.cancel()
		}
	}

	engine.mu.Unlock()

	if !workerRunning {
		engine.setRunState(agentID, "stopped", nil)
		engine.Emit("agent", agentID, nil)
	}

	engine.configMu.Unlock()
	engine.Emit("goal", agentID, goal)

	return nil
}
