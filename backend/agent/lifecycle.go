package agent

import (
	"context"
	"database/sql"
	"errors"
	"log/slog"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func (engine *Engine) Create(projectID, name, providerID, approverProviderID, parentID string) (domain.Agent, error) {
	return engine.CreateWithModels(projectID, name,
		domain.ModelChoice{ProviderID: providerID},
		domain.ModelChoice{ProviderID: approverProviderID}, parentID)
}

func (engine *Engine) CreateWithModels(projectID, name string, mainChoice, approverChoice domain.ModelChoice, parentID string) (domain.Agent, error) {
	return engine.CreateWithModelsFor("", projectID, name, mainChoice, approverChoice, parentID)
}

func (engine *Engine) CreateWithModelsFor(
	userID, projectID, name string,
	mainChoice, approverChoice domain.ModelChoice,
	parentID string,
) (domain.Agent, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	return engine.createWithModels(userID, projectID, name, mainChoice, approverChoice, parentID, nil)
}

// Caller holds configMu. A delegated task can commit its initial input and
// retry receipt in the same transaction that publishes the child.
func (engine *Engine) createWithModels(
	userID, projectID, name string,
	mainChoice, approverChoice domain.ModelChoice,
	parentID string,
	task *subagentSpawn,
	options ...ProjectTaskOptions,
) (domain.Agent, error) {
	if engine.agentRemoving(parentID) {
		return domain.Agent{}, errAgentRemoving
	}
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
	allowPrivateDefault := (userID == "" || userID == project.Owner()) && parentID == ""
	if !allowPrivateDefault {
		for _, choice := range []domain.ModelChoice{mainChoice, approverChoice} {
			if choice.ProviderID == "" {
				continue
			}
			owner, err := engine.providerOwner(choice.ProviderID)
			if err != nil {
				return domain.Agent{}, err
			}
			if owner != "" {
				found, err := engine.Store.ProjectHasModel(projectID, choice.ProviderID, choice.ModelID)
				if err != nil || !found {
					return domain.Agent{}, errors.New("private model is not configured in this project")
				}
			}
		}
	}

	mainChoice, err := engine.resolveScopedChoiceWithDefaults(ProjectModels, project.Owner(), mainChoice, "main", allowPrivateDefault)
	if err != nil {
		return domain.Agent{}, err
	}

	role, err := engine.childRole(parentID, projectID)
	if err != nil {
		return domain.Agent{}, err
	}
	if role == "main" {
		approverChoice, err = engine.resolveScopedChoiceWithDefaults(ProjectModels, project.Owner(), approverChoice, "approver", allowPrivateDefault)
		if err != nil {
			return domain.Agent{}, err
		}
	}

	mainAgent := domain.Agent{
		ID:        NewID(),
		ProjectID: projectID,
		ParentID:  parentID,
		Name:      name,
		Role:      role,

		ProviderID:     mainChoice.ProviderID,
		ModelID:        mainChoice.ModelID,
		ReasoningLevel: mainChoice.ReasoningLevel,

		ApproverID: NewID(),
		Status:     "idle",
	}

	if len(options) > 0 {
		mainAgent.TaskSources = options[0].TaskSources
		if options[0].SeparateWorktree {
			mainAgent.TaskWorktreeID = mainAgent.ID
		}
	}

	if role == "subagent" {
		var parent domain.Agent
		if err := engine.Store.Load("agent", parentID, &parent); err != nil {
			return domain.Agent{}, err
		}
		shared, err := engine.familyApprover(parent)
		if err != nil {
			return domain.Agent{}, err
		}
		if (approverChoice.ProviderID != "" && approverChoice.ProviderID != shared.ProviderID) ||
			(approverChoice.ModelID != "" && approverChoice.ModelID != shared.ModelID) ||
			(approverChoice.ReasoningLevel != "" && approverChoice.ReasoningLevel != shared.ReasoningLevel) {
			return domain.Agent{}, errors.New("subagents must use their main agent's shared auto-approver")
		}
		mainAgent.ApproverID = shared.ID
		mainAgent.TaskWorktreeID = parent.TaskWorktreeID
		if task != nil {
			mainAgent.AgentType = task.agentType
			return mainAgent, engine.saveSubagentTask(mainAgent, *task)
		}
		if err := engine.saveAgent(mainAgent); err != nil {
			return domain.Agent{}, err
		}
		return mainAgent, nil
	}

	approver := domain.Agent{
		ID:             mainAgent.ApproverID,
		ProjectID:      projectID,
		ParentID:       mainAgent.ID,
		TaskWorktreeID: mainAgent.TaskWorktreeID,

		Name:       "Auto-Approver",
		Role:       "approver",
		ProviderID: approverChoice.ProviderID,

		ModelID:        approverChoice.ModelID,
		ReasoningLevel: approverChoice.ReasoningLevel,
		Status:         "idle",
	}
	if err := engine.saveAgent(approver); err != nil {
		return domain.Agent{}, err
	}

	if err := engine.saveAgent(mainAgent); err != nil {
		_ = engine.Store.Remove("agent", approver.ID)
		return domain.Agent{}, err
	}

	return mainAgent, nil
}

func (engine *Engine) childRole(parentID, projectID string) (string, error) {
	if parentID == "" {
		return "main", nil
	}

	var parent domain.Agent
	if err := engine.Store.Load("agent", parentID, &parent); err != nil {
		return "", err
	}

	if parent.Role != "main" || parent.ProjectID != projectID {
		return "", errors.New("only main agents may create subagents in their own project")
	}

	return "subagent", nil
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

	if err := engine.appendMessage(agentID, "event", text, "", "", ""); err != nil {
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
	return engine.startAgent(agentRecord, false)
}

func (engine *Engine) startAgent(agentRecord domain.Agent, steering bool) error {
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
	if sampling := engine.activeSampling[agentID]; steering && sampling != nil && sampling.interruptible {
		sampling.cancel(errSamplingSteered)
	}

	if wakeChannel := engine.wake[agentID]; wakeChannel != nil {
		select {
		case wakeChannel <- struct{}{}:
		default:
		}
	}

	if engine.running[agentID] != nil {
		engine.mu.Unlock()
		return nil
	}

	workerContext, cancel := context.WithCancel(engine.ctx)
	engine.running[agentID] = cancel
	engine.wake[agentID] = make(chan struct{}, 1)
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
	delete(engine.wake, agentID)
	delete(engine.pendingChildReports, agentID)
}

func (engine *Engine) runAgent(ctx context.Context, agentID string, cancel context.CancelFunc) {
	defer engine.workers.Done()
	defer cancel()

	for {
		processedRevision, runError := engine.loop(ctx, agentID)
		if providers.IsCyberPolicyError(runError) {
			resumed, handoverError := engine.recoverPolicyRejection(ctx, agentID, runError)
			if handoverError != nil {
				runError = handoverError
			} else if resumed {
				continue
			}
		}

		engine.configMu.Lock()

		if runError == nil {
			runError = ctx.Err()
		}

		engine.mu.Lock()
		hasNewInput := engine.inputRevisions[agentID] > processedRevision
		engine.mu.Unlock()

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
			if err := engine.setInputStatus(agentID, "active", "completed"); err != nil {
				runError = err
			} else if next, err := engine.deliverInputs(agentID, true); err != nil {
				runError = err
			} else if next {
				engine.configMu.Unlock()
				continue
			}
		}

		var waiting *questionWaitingError
		if runError != nil && engine.ctx.Err() == nil && !errors.As(runError, &waiting) {
			status := "blocked"

			if errors.Is(runError, context.Canceled) {
				status = "paused"
			}

			var stopped *goalStoppedError
			if errors.As(runError, &stopped) && stopped.Status == "paused" {
				status = "paused"
			}

			_ = engine.setInputStatus(agentID, "active", status)
			_ = engine.setInputStatus(agentID, "pending", status)
		}

		engine.invalidate(agentID)
		// Keep the running pin while remote teardown runs, but let unrelated
		// configuration and lifecycle requests continue in the meantime.
		engine.configMu.Unlock()
		engine.releaseConnection(agentID)
		engine.configMu.Lock()
		engine.removeWorker(agentID)
		finished := engine.finishAgent(agentID, runError)
		engine.mu.Lock()
		restart := engine.inputRevisions[agentID] > processedRevision && !engine.stopRequested[agentID] && engine.ctx.Err() == nil
		engine.mu.Unlock()

		if finished && restart && clarified {
			var record domain.Agent
			if engine.Store.Load("agent", agentID, &record) == nil {
				_ = engine.resumeBlockedInputs(agentID)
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

		var stopped *goalStoppedError
		if errors.As(runError, &stopped) {
			status = "blocked"

			if stopped.Status == "paused" {
				status, failure = "stopped", ""
			}
		}
		var waiting *questionWaitingError
		if errors.As(runError, &waiting) {
			status, failure = "waiting", ""
		}
	}

	// Process cancellation is not a user stop. Retain a restart marker even
	// for notification-driven turns that have no active input or goal.
	engine.mu.Lock()
	explicitStop := engine.stopRequested[agentID]
	engine.mu.Unlock()
	var goalStop *goalStoppedError
	if engine.ctx.Err() != nil && runError != nil && !explicitStop && !errors.As(runError, &goalStop) &&
		!providers.IsCyberPolicyError(runError) {
		status, failure = "interrupted", ""
		runError = nil
	}

	phase := status
	var waiting *questionWaitingError
	if errors.As(runError, &waiting) && phase == "waiting" {
		phase = "waiting_question"
	}
	applied, err := engine.writeAgentRun(status, failure, agentRunState(agentID, phase, runError), false)
	if err != nil {
		slog.Error("persist agent completion", "agent", agentID, "error", err)
	}
	return applied
}

func (engine *Engine) Stop(agentID string) error {
	return engine.stopAgent(agentID, "Paused by the user", false)
}

func (engine *Engine) agentStop(agentID string) (agentStopRecord, error) {
	var stop agentStopRecord
	err := engine.Store.Load("agent_stop", agentID, &stop)
	if errors.Is(err, sql.ErrNoRows) {
		err = nil
	}
	return stop, err
}

func (engine *Engine) stopAgent(agentID, reason string, byParent bool) error {
	engine.configMu.Lock()
	if byParent {
		stop, err := engine.agentStop(agentID)
		if err != nil || (stop.Requested && !stop.ByParent) {
			engine.configMu.Unlock()
			return err // Preserve a stronger user stop across a repeated stop request.
		}
	}
	writes := []datastore.ResourceWrite{
		{
			Kind:   "agent_stop",
			ID:     agentID,
			Parent: agentID,
			Value: agentStopRecord{
				AgentID:   agentID,
				Requested: true,
				ByParent:  byParent,
			},
		},
	}

	goal, err := engine.CurrentGoal(agentID)
	if err != nil {
		engine.configMu.Unlock()
		return err
	}

	if goal != nil && goal.Status == "active" {
		goal.Status, goal.Reason = "paused", reason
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
	engine.closeMCPServers(agentID)

	return nil
}
