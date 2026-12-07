package agent

import (
	"context"
	"errors"
	"log/slog"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func (engine *Engine) editorSelection(projectID, agentID string) (domain.Project, domain.Agent, error) {
	var project domain.Project
	var selected domain.Agent

	if err := engine.Store.Load("project", projectID, &project); err != nil {
		return project, selected, err
	}

	if agentID != "" {
		if err := engine.Store.Load("agent", agentID, &selected); err != nil {
			return project, selected, err
		}

		if selected.ProjectID != projectID || selected.Role == "approver" {
			return project, selected, errors.New("select a working agent from this project for VS Code")
		}

		return project, selected, nil
	}

	// Selecting a default owner must not decode every agent's large summary.
	for offset := 0; ; offset += 500 {
		records, err := engine.Store.ListFields("agent", &projectID, 500, offset, []string{"id", "role", "parentId"})
		if err != nil {
			return project, selected, err
		}
		for _, record := range records {
			if stringArg(record, "role") != "approver" && stringArg(record, "parentId") == "" {
				err := engine.Store.Load("agent", stringArg(record, "id"), &selected)
				return project, selected, err
			}
		}
		if len(records) < 500 {
			break
		}
	}

	return project, selected, nil
}

func (engine *Engine) CurrentEditor(projectID, agentID string) (domain.EditorSession, error) {
	project, selected, err := engine.editorSelection(projectID, agentID)
	if err != nil {
		return domain.EditorSession{}, err
	}

	return engine.Editors.CurrentFor(project, selected.ID), nil
}

// Starting an editor is an explicit user action. Provisioning and package
// installation stay in the same managed guest used by subsequent agent tools.
func (engine *Engine) StartEditor(ctx context.Context, projectID, agentID string) (domain.EditorSession, error) {
	return engine.withEditorEnvironment(ctx, projectID, agentID, func(ctx context.Context, connection *remote.Connection, machine domain.Machine, project domain.Project, target remote.EditorTarget) (domain.EditorSession, error) {
		return engine.Editors.StartFor(ctx, project, target)
	})
}

// withEditorEnvironment shares source/credential preparation and holds the
// existing project, agent and VM activity guards until use returns. Terminal
// callers deliberately keep use running until the PTY has been closed.
func (engine *Engine) withEditorEnvironment(ctx context.Context, projectID, agentID string, use func(context.Context, *remote.Connection, domain.Machine, domain.Project, remote.EditorTarget) (domain.EditorSession, error)) (domain.EditorSession, error) {
	placement := vmStorageFailover{}
	for {
		var machineID string
		session, err := engine.withEditorEnvironmentOnMachine(ctx, projectID, agentID, placement.excluded, &machineID, use)
		if !placement.retry(ctx, machineID, err) {
			return session, placement.result(err)
		}
	}
}

func (engine *Engine) withEditorEnvironmentOnMachine(ctx context.Context, projectID, agentID string, excluded map[string]bool, failedMachine *string, use func(context.Context, *remote.Connection, domain.Machine, domain.Project, remote.EditorTarget) (domain.EditorSession, error)) (domain.EditorSession, error) {
	remote.ReportStartupPhase(ctx, "selecting_environment")
	started, phaseStarted := time.Now(), time.Now()
	phaseTimes := map[string]int64{}
	mark := func(phase string) {
		phaseTimes[phase] = time.Since(phaseStarted).Milliseconds()
		phaseStarted = time.Now()
	}
	preparationFinished, ready := false, false
	finishPreparation := func() {
		if !preparationFinished {
			preparationFinished = true
			// Preparation only: an open terminal can keep use() alive for hours.
			// Phase durations distinguish warm validation/source preparation from
			// VM setup (which may include a boot), not an assumed kernel boot time.
			slog.Info("workspace environment preparation", "project", projectID, "agent", agentID,
				"warm", ready, "duration_ms", time.Since(started).Milliseconds(), "phases_ms", phaseTimes)
		}
	}
	defer finishPreparation()
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()

	stop := context.AfterFunc(engine.ctx, cancel)
	defer stop()

	unlockProject, err := engine.projectGates.LockContext(ctx, projectID)
	if err != nil {
		return domain.EditorSession{}, err
	}
	engine.configMu.Lock()
	if err := engine.projectEnvironmentAvailable(projectID); err != nil {
		engine.configMu.Unlock()
		unlockProject()
		return domain.EditorSession{}, err
	}
	engine.mu.Lock()

	if err := engine.ctx.Err(); err != nil {
		engine.mu.Unlock()
		engine.configMu.Unlock()
		unlockProject()

		return domain.EditorSession{}, err
	}

	// Provisioning happens before the editor supervisor exists. Include it in
	// shutdown so no SSH preparation or database write outlives the service.
	engine.workers.Add(1)
	engine.mu.Unlock()
	defer engine.workers.Done()

	project, selected, err := engine.editorSelection(projectID, agentID)
	if err != nil {
		engine.configMu.Unlock()
		unlockProject()
		return domain.EditorSession{}, err
	}

	engine.mu.Lock()
	engine.editorPreparing[projectID]++

	engine.preparing[remote.EditorScopeID(projectID, "")]++

	engine.mu.Unlock()
	engine.configMu.Unlock()
	unlockProject()
	defer func() {
		engine.mu.Lock()
		engine.editorPreparing[projectID]--

		if engine.editorPreparing[projectID] == 0 {
			delete(engine.editorPreparing, projectID)
		}

		scope := remote.EditorScopeID(projectID, selected.ID)
		engine.preparing[scope]--
		if engine.preparing[scope] == 0 {
			delete(engine.preparing, scope)
		}

		engine.mu.Unlock()
		engine.scheduleVMIdleCheck(remote.EditorScopeID(projectID, selected.ID))
	}()

	identity, err := engine.ProjectCommitIdentity(project)
	if err != nil {
		return domain.EditorSession{}, err
	}
	mark("selection_and_identity")

	var connection *remote.Connection
	var machine domain.Machine
	scope := remote.EditorScopeID(project.ID, selected.ID)
	leaseOwner := selected.ID
	remote.ReportStartupPhase(ctx, "connecting")

	if selected.ID != "" {
		connection, machine, project, err = engine.connectWithReadinessCandidate(ctx, selected, true, excluded)
	} else {
		owner := "ide-prepare:" + scope + ":" + NewID()
		leaseOwner = owner
		defer engine.Remote.Release(owner)

		connect := engine.Remote.Connect
		if len(excluded) > 0 {
			connect = engine.Remote.ConnectVMFallback
		}
		connection, machine, err = connect(ctx, project, owner, "", excluded)
		if err == nil {
			project, err = engine.Remote.ResolveProject(ctx, connection, machine, project)
			if err != nil {
				connection.Close()
			}
		}
	}

	if err != nil {
		return domain.EditorSession{}, err
	}
	mark("connection")
	remote.ReportStartupPhase(ctx, "checking_environment")
	var status domain.SandboxStatus
	if selected.ID != "" {
		status, ready = engine.reuseReadyConnection(ctx, selected, connection, machine, project)
		// A changed fingerprint or boot invalidates the transport's resolved
		// placement/storage as well as sources. Reconnect before cold preparation.
		if entry := engine.connectionEntry(selected.ID); entry != nil {
			entry.mutex.Lock()
			reconnect := entry.connection == nil || entry.connection.Client != connection.Client
			entry.mutex.Unlock()
			if reconnect {
				ready = false // A readiness proof belongs to the old transport.
				connection.Close()
				connection, machine, project, err = engine.connectWithReadinessCandidate(ctx, selected, false, excluded)
				if err != nil {
					return domain.EditorSession{}, err
				}
			}
		}
	}
	mark("readiness_validation")
	defer connection.Close()
	// Cached agent connections may expire independently while a terminal is
	// still open. Retain the selected pool/GPU lease for this whole operation.
	lease := "workspace:" + NewID()
	engine.Remote.Hold(leaseOwner, lease)
	defer engine.Remote.Release("job:" + lease)

	if len(machine.Storage) > 0 && len(machine.StorageMounts) == 0 {
		machine.StorageMounts, err = engine.Remote.PrepareStorage(ctx, connection, machine, project)
		if err != nil {
			return domain.EditorSession{}, err
		}
	}

	if len(machine.GPUDevices) > 0 && selected.ID == "" {
		return domain.EditorSession{}, errors.New("create a conversation before starting a GPU-backed editor")
	}

	temporary := engine.environmentTemporaryDirectory(scope)
	if !ready {
		remote.ReportStartupPhase(ctx, "preparing_environment")
		if err := remote.CheckRuntime(ctx, connection); err != nil {
			return domain.EditorSession{}, err
		}
		mark("runtime_check")

		if err := prepareRemoteWorkspace(ctx, connection, project.Directory, temporary); err != nil {
			return domain.EditorSession{}, err
		}
		mark("workspace")

		var preparationError error
		status, preparationError = remote.InspectSandboxWithError(ctx, connection, machine)
		mark("sandbox_inspection")
		preparedBootID := ""
		if status.Error == "" && status.Level == remote.SandboxMicroVM && machine.MicroVMCommand == "" {
			if err := engine.rememberMicroVM(domain.Agent{ID: scope, ProjectID: project.ID}, machine, project, status.Level); err != nil {
				return domain.EditorSession{}, err
			}
			var proof map[string]any
			proof, err = engine.manageVM(ctx, connection, machine, "prepare", remote.Execution{
				AgentID:            scope,
				ProjectID:          project.ID,
				Workspace:          project.Directory,
				TemporaryDirectory: temporary,
			})
			if err != nil {
				status.Error = err.Error()
				preparationError = err
			} else {
				preparedBootID = stringArg(proof, "bootId")
			}
		}
		mark("vm_prepare")

		if err := engine.rememberSandboxStatus(machine, status); err != nil {
			return domain.EditorSession{}, err
		}

		if status.Error != "" {
			*failedMachine = machine.ID
			if preparationError != nil {
				return domain.EditorSession{}, preparationError
			}
			return domain.EditorSession{}, errors.New(status.Error)
		}

		remote.ReportStartupPhase(ctx, "preparing_sources")
		sourceScope := scope
		if selected.ID != "" {
			sourceScope = selected.ID
		}
		if err := engine.prepareProjectSources(ctx, connection, machine, project, sourceScope); err != nil {
			return domain.EditorSession{}, err
		}
		mark("sources_and_credentials")
		if selected.ID != "" {
			engine.rememberReadyConnection(ctx, selected, connection, machine, project, status, preparedBootID)
		}
		mark("readiness_receipt")
	}
	finishPreparation()

	return use(
		ctx,
		connection,
		machine,
		project,
		remote.EditorTarget{
			AgentID:            selected.ID,
			TaskWorktreeID:     selected.TaskWorktreeID,
			TaskCheckoutPath:   taskCheckoutPath(project),
			MachineID:          machine.ID,
			CommitIdentity:     identity,
			RuntimeLock:        engine.vmOperation(scope, machine.ID),
			Recovery:           engine,
			TemporaryDirectory: temporary,
			PreparedSandbox:    status.Level,
		},
	)
}
