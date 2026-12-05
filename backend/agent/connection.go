package agent

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

type ProjectConnectionError struct {
	Cause   error
	HostKey domain.SSHHostKey
}

func (failure *ProjectConnectionError) Error() string {
	return "project connection failed: " + failure.Cause.Error()
}

func (failure *ProjectConnectionError) Unwrap() error {
	return failure.Cause
}

type agentConnection struct {
	mutex      connectionMutex
	connection *remote.Connection
	machine    domain.Machine
	projectKey string
	project    domain.Project
	sourcesKey string
	ready      *connectionReadiness
	expiry     *time.Timer
}

// Connection state sometimes covers remote setup. Waiters must be cancellable
// even when another operation is stuck in that setup. Lock keeps the usual
// interface for short, non-I/O state transitions elsewhere in the engine.
type connectionMutex struct {
	once sync.Once
	gate chan struct{}
}

func (mutex *connectionMutex) LockContext(ctx context.Context) error {
	mutex.once.Do(func() { mutex.gate = make(chan struct{}, 1) })
	if err := ctx.Err(); err != nil {
		return err
	}
	select {
	case mutex.gate <- struct{}{}:
		if err := ctx.Err(); err != nil {
			mutex.Unlock()
			return err
		}
		return nil
	case <-ctx.Done():
		return ctx.Err()
	}
}

func (mutex *connectionMutex) Lock()   { _ = mutex.LockContext(context.Background()) }
func (mutex *connectionMutex) Unlock() { <-mutex.gate }

func (engine *Engine) connectionEntry(agentID string) *agentConnection {
	engine.mu.Lock()
	defer engine.mu.Unlock()

	if engine.ctx.Err() != nil {
		return nil
	}

	entry := engine.connections[agentID]
	if entry == nil {
		entry = &agentConnection{}
		engine.connections[agentID] = entry
	}

	return entry
}

func (engine *Engine) connect(ctx context.Context, agentRecord domain.Agent) (*remote.Connection, domain.Machine, domain.Project, error) {
	return engine.connectWithReadinessCandidate(ctx, agentRecord, false, nil)
}

// A caller that requests a readiness candidate must validate the fingerprint
// and live VM generation before use, or discard and reconnect it.
func (engine *Engine) connectWithReadinessCandidate(ctx context.Context, agentRecord domain.Agent, candidate bool, excluded map[string]bool) (*remote.Connection, domain.Machine, domain.Project, error) {
	// A cascade can detach an old connection asynchronously. Wait only for
	// this agent's teardown before allocating another lease with its owner ID.
	for {
		engine.mu.Lock()
		cleanup := engine.connectionCleanup[agentRecord.ID]
		engine.mu.Unlock()
		if cleanup == nil {
			break
		}
		select {
		case <-cleanup:
		case <-ctx.Done():
			return nil, domain.Machine{}, domain.Project{}, ctx.Err()
		}
	}
	if err := engine.Store.Load("agent", agentRecord.ID, &agentRecord); err != nil {
		return nil, domain.Machine{}, domain.Project{}, err
	}
	if err := engine.projectEnvironmentAvailable(agentRecord.ProjectID); err != nil {
		return nil, domain.Machine{}, domain.Project{}, err
	}
	owner, err := engine.vmOwner(agentRecord.ID)
	if err != nil {
		return nil, domain.Machine{}, domain.Project{}, err
	}
	preferredMachine := agentRecord.MachineID
	if owner.ID != agentRecord.ID && owner.MachineID != "" {
		preferredMachine = owner.MachineID
	}

	var project domain.Project
	if err := engine.Store.Load("project", agentRecord.ProjectID, &project); err != nil {
		return nil, domain.Machine{}, project, err
	}

	entry := engine.connectionEntry(agentRecord.ID)
	if entry == nil {
		return nil, domain.Machine{}, project, engine.ctx.Err()
	}

	if err := entry.mutex.LockContext(ctx); err != nil {
		return nil, domain.Machine{}, project, err
	}
	locked := true
	defer func() {
		if locked {
			entry.mutex.Unlock()
		}
	}()

	projectKey := JSON(project)

	for {
		if err := ctx.Err(); err != nil {
			return nil, domain.Machine{}, project, err
		}
		if entry.connection != nil {
			original := entry.connection
			retained, retainError := original.Retain()
			snapshot := &agentConnection{connection: retained, machine: entry.machine, projectKey: entry.projectKey}
			// State ownership must not cover SSH traffic: another agent's slow
			// availability/receipt probe must not queue an already warm terminal.
			entry.mutex.Unlock()
			locked = false
			probe, cancel := context.WithTimeout(ctx, 5*time.Second)
			eligible := !excluded[snapshot.machine.ID] && (len(excluded) == 0 || remote.BuiltInMicroVMTarget(snapshot.machine))
			alive := eligible && retainError == nil && engine.canReuseConnection(probe, snapshot, projectKey, preferredMachine)
			cancel()
			if retained != nil {
				retained.Close()
			}
			if err := entry.mutex.LockContext(ctx); err != nil {
				return nil, domain.Machine{}, project, err
			}
			locked = true
			if entry.connection != original {
				continue // Invalidation/reconnect won the race; validate the new state.
			}

			if !alive {
				engine.closeMCPServers(agentRecord.ID)
				entry.connection.Close()
				entry.connection = nil
				entry.sourcesKey = ""
				entry.ready = nil
			}
		}

		reused := entry.connection != nil
		if entry.connection == nil {
			if ctx.Value(agentConnectionProgress{}) != nil {
				engine.reportConnectionPhase(ctx, agentRecord.ID, "connecting")
			}
			connect := engine.Remote.Connect
			if len(excluded) > 0 {
				connect = engine.Remote.ConnectVMFallback
			}
			connection, machine, err := connect(ctx, project, agentRecord.ID, preferredMachine, excluded)
			if err != nil {
				return nil, machine, project, &ProjectConnectionError{Cause: err}
			}

			if err := remote.CheckRuntime(ctx, connection); err != nil {
				connection.Close()
				engine.Remote.Release(agentRecord.ID)

				return nil, machine, project, &ProjectConnectionError{Cause: err}
			}

			engine.reportConnectionPhase(ctx, agentRecord.ID, "workspace")
			resolved, err := engine.Remote.ResolveProject(ctx, connection, machine, project)
			if err == nil {
				machine.StorageMounts, err = engine.Remote.PrepareStorage(ctx, connection, machine, resolved)
			}

			if err != nil {
				connection.Close()
				engine.Remote.Release(agentRecord.ID)

				return nil, machine, project, &ProjectConnectionError{Cause: err}
			}

			entry.connection, entry.machine, entry.projectKey = connection, machine, projectKey
			entry.project = resolved
			entry.sourcesKey = ""
			entry.ready = nil

			if agentRecord.MachineID != machine.ID {
				previous := agentRecord.MachineID
				engine.invalidate(agentRecord.ID)

				if err := engine.patchAgent(agentRecord.ID, map[string]any{"machineId": machine.ID}); err != nil {
					connection.Close()
					entry.connection = nil
					engine.Remote.Release(agentRecord.ID)

					return nil, machine, project, err
				}

				if previous != "" {
					engine.Emit("failover", agentRecord.ID, map[string]string{"machineId": machine.ID})
				}
			}
		}

		// A fresh connection already resolved the workspace above. Running the
		// remote receipt script twice adds contention to simultaneous child startup.
		useCandidate := false
		if reused && project.ManagedWorkspace && candidate && entry.ready != nil {
			known, err := engine.Remote.KnownProjectDirectory(project, entry.machine.ID)
			useCandidate = err == nil && known != "" && known == entry.project.Directory
		}
		if reused && project.ManagedWorkspace && !useCandidate {
			original, machine := entry.connection, entry.machine
			retained, err := original.Retain()
			if err != nil {
				return nil, machine, project, &ProjectConnectionError{Cause: err}
			}
			entry.mutex.Unlock()
			locked = false
			resolved, err := engine.Remote.ResolveProject(ctx, retained, machine, project)
			retained.Close()
			if err := entry.mutex.LockContext(ctx); err != nil {
				return nil, machine, project, err
			}
			locked = true
			if entry.connection != original {
				continue // Never publish a receipt for a replaced transport/scope.
			}
			if err != nil {
				return nil, entry.machine, project, &ProjectConnectionError{Cause: err}
			}

			entry.project = resolved
		}
		break
	}

	if entry.expiry != nil {
		entry.expiry.Stop()
	}

	entry.expiry = time.AfterFunc(time.Minute, func() {
		engine.mu.Lock()
		running := engine.running[agentRecord.ID] != nil
		engine.mu.Unlock()

		if !running {
			engine.releaseConnection(agentRecord.ID)
		}
	})

	retained, err := entry.connection.Retain()

	return retained, entry.machine, entry.project, err
}

// CheckAgentConnection prepares an already accepted task. Pinning the lifecycle
// prevents deletion while a handshake is in flight;
// the global configuration lock is released before any network operation.
func (engine *Engine) CheckAgentConnection(ctx context.Context, agentID string) domain.MachineConnectionCheck {
	return engine.checkAgentConnection(context.WithValue(ctx, manualConnectionCheck{}, true), agentID, false)
}

type manualConnectionCheck struct{}
type agentConnectionProgress struct{}

func (engine *Engine) reportConnectionPhase(ctx context.Context, agentID, phase string) {
	if ctx.Value(manualConnectionCheck{}) == nil {
		engine.setRunState(agentID, phase, nil)
	}
}

func (engine *Engine) checkAgentConnection(ctx context.Context, agentID string, reuseSources bool) domain.MachineConnectionCheck {
	result, _ := engine.prepareAgentConnection(ctx, agentID, reuseSources)
	return result
}

func (engine *Engine) prepareAgentConnection(ctx context.Context, agentID string, reuseSources bool) (domain.MachineConnectionCheck, error) {
	engine.configMu.Lock()
	if engine.agentRemoving(agentID) {
		engine.configMu.Unlock()
		return domain.MachineConnectionCheck{Error: errAgentRemoving.Error()}, errAgentRemoving
	}
	var record domain.Agent
	err := engine.Store.Load("agent", agentID, &record)
	if err != nil || record.Role == "approver" || engine.ctx.Err() != nil {
		engine.configMu.Unlock()

		if err != nil {
			return domain.MachineConnectionCheck{Error: err.Error()}, err
		}

		if engine.ctx.Err() != nil {
			return domain.MachineConnectionCheck{Error: engine.ctx.Err().Error()}, engine.ctx.Err()
		}

		err := errors.New("send instructions to the main agent")
		return domain.MachineConnectionCheck{Error: err.Error()}, err
	}

	if err := engine.projectEnvironmentAvailable(record.ProjectID); err != nil {
		engine.configMu.Unlock()
		return domain.MachineConnectionCheck{Error: err.Error()}, err
	}
	engine.mu.Lock()
	engine.preparing[agentID]++
	engine.mu.Unlock()
	engine.configMu.Unlock()
	defer func() {
		engine.mu.Lock()
		engine.preparing[agentID]--

		if engine.preparing[agentID] == 0 {
			delete(engine.preparing, agentID)
		}

		engine.mu.Unlock()
		engine.scheduleVMIdleCheck(agentID)
	}()

	ctx, cancel := context.WithCancel(ctx)
	defer cancel()

	stop := context.AfterFunc(engine.ctx, cancel)
	defer stop()

	// Take the project snapshot after any repository selection already in
	// progress. New selections will see the preparation count above.
	unlock, err := engine.projectGates.LockContext(ctx, record.ProjectID)
	if err != nil {
		return domain.MachineConnectionCheck{Error: err.Error()}, err
	}
	unlock()

	var result domain.MachineConnectionCheck
	if reuseSources {
		// The background worker already retries transport failures. Its phases
		// bound setup and inactivity independently, including long Git transfers.
		result, err = engine.checkAgentConnectionAttempt(ctx, record, true)
	} else {
		err = retryConnectionPreparation(ctx, 45*time.Minute, 250*time.Millisecond, func(attempt context.Context) error {
			var failure error
			result, failure = engine.checkAgentConnectionAttempt(attempt, record, false)
			return failure
		})
	}
	if err != nil {
		result.Connected = false
		result.Error = err.Error()
	}

	return result, err
}

// Only harness-owned, idempotent startup preparation is eligible for retry.
// Keep the typed failure until the retry decision; the public diagnostics use
// strings and must not be used to classify authentication or permission errors.
func (engine *Engine) checkAgentConnectionAttempt(ctx context.Context, record domain.Agent, reuseSources bool) (domain.MachineConnectionCheck, error) {
	placement := vmStorageFailover{}
	for {
		result, err := engine.checkAgentConnectionOnMachine(ctx, record, reuseSources, placement.excluded)
		if !placement.retry(ctx, result.Sandbox.MachineID, err) {
			return result, placement.result(err)
		}
	}
}

type vmStorageFailover struct {
	excluded map[string]bool
	failures []error
}

func (placement *vmStorageFailover) retry(ctx context.Context, machineID string, err error) bool {
	var capacity *remote.VMStorageFull
	if ctx.Err() != nil || !strings.Contains(machineID, "/") || placement.excluded[machineID] || !errors.As(err, &capacity) {
		return false
	}
	if placement.excluded == nil {
		placement.excluded = make(map[string]bool)
	}
	placement.excluded[machineID] = true
	placement.failures = append(placement.failures, fmt.Errorf("%s: %w", machineID, err))
	return true
}

func (placement *vmStorageFailover) result(err error) error {
	if len(placement.failures) == 0 || err == nil {
		return err
	}
	return errors.Join(append(placement.failures, err)...)
}

func (engine *Engine) checkAgentConnectionOnMachine(ctx context.Context, record domain.Agent, reuseSources bool, excluded map[string]bool) (domain.MachineConnectionCheck, error) {
	agentID := record.ID
	withProgress := context.WithValue(ctx, agentConnectionProgress{}, true)
	connectContext, cancelConnect := context.WithTimeout(withProgress, 3*time.Minute)
	connection, machine, project, err := engine.connectWithReadinessCandidate(connectContext, record, reuseSources, excluded)
	cancelConnect()
	if err != nil {
		return domain.MachineConnectionCheck{Error: err.Error(), HostKey: remote.HostKeyChallenge(err)}, err
	}
	defer func() {
		if connection != nil {
			connection.Close()
		}
	}()
	if reuseSources {
		if status, ok := engine.reuseReadyConnection(ctx, record, connection, machine, project); ok {
			return domain.MachineConnectionCheck{Connected: true, Sandbox: status}, nil
		}
		if entry := engine.connectionEntry(record.ID); entry != nil {
			entry.mutex.Lock()
			reconnect := entry.connection == nil
			entry.mutex.Unlock()
			if reconnect {
				connection.Close()
				reconnectContext, cancel := context.WithTimeout(withProgress, 3*time.Minute)
				connection, machine, project, err = engine.connectWithReadinessCandidate(reconnectContext, record, false, excluded)
				cancel()
				if err != nil {
					return domain.MachineConnectionCheck{Error: err.Error(), HostKey: remote.HostKeyChallenge(err)}, err
				}
			}
		}
	} else if entry := engine.connectionEntry(record.ID); entry != nil {
		entry.mutex.Lock()
		entry.ready = nil
		entry.mutex.Unlock()
	}

	// A cached SSH transport does not prove that its VM runtime still boots.
	// Recheck before inference, and retain failures for the machine diagnostics.
	// VM setup has its own budget, including a possible cold boot. It must not
	// consume the time allowed for the subsequent repository inspection.
	sandboxContext, cancelSandbox := context.WithTimeout(ctx, remote.ManagedVMSetupTimeout)
	sandboxContext = remote.WithStartupProgress(sandboxContext, func(phase string) {
		engine.reportConnectionPhase(ctx, agentID, phase)
		remote.ReportStartupPhase(ctx, phase)
	})
	engine.reportConnectionPhase(ctx, agentID, "checking_sandbox")
	status, preparationError := remote.InspectSandboxWithError(sandboxContext, connection, machine)
	preparedBootID := ""
	if status.Error == "" && status.Level == remote.SandboxMicroVM && machine.MicroVMCommand == "" {
		engine.reportConnectionPhase(ctx, agentID, "sandbox")
		temporary, err := engine.temporaryDirectory(record.ID)
		if err != nil {
			status.Error = err.Error()
			preparationError = err
		} else if err := prepareRemoteWorkspace(sandboxContext, connection, project.Directory, temporary); err != nil {
			status.Error = err.Error()
			preparationError = err
		} else if err := engine.rememberMicroVM(record, machine, project, status.Level); err != nil {
			status.Error = err.Error()
			preparationError = err
		} else if proof, err := engine.manageVM(sandboxContext, connection, machine, "prepare", remote.Execution{
			AgentID:            record.ID,
			ProjectID:          project.ID,
			Workspace:          project.Directory,
			TemporaryDirectory: temporary,
		}); err != nil {
			status.Error = err.Error()
			preparationError = err
		} else {
			preparedBootID = stringArg(proof, "bootId")
		}
	}
	cancelSandbox()

	if err := engine.rememberSandboxStatus(machine, status); err != nil {
		return domain.MachineConnectionCheck{Error: err.Error(), Sandbox: status}, err
	}

	if status.Error != "" {
		return domain.MachineConnectionCheck{Error: status.Error, Sandbox: status}, preparationError
	}

	if err := engine.prepareProjectSourcesForConnection(ctx, connection, machine, project, record.ID, reuseSources); err != nil {
		return domain.MachineConnectionCheck{Error: err.Error(), Sandbox: status, HostKey: remote.HostKeyChallenge(err)}, err
	}
	engine.rememberReadyConnection(ctx, record, connection, machine, project, status, preparedBootID)

	return domain.MachineConnectionCheck{Connected: true, Sandbox: status}, nil
}

func (engine *Engine) requireConnection(ctx context.Context, agentID string) error {
	return retryConnectionUntilReady(ctx, time.Second, time.Minute, func(attempt context.Context) error {
		result, err := engine.prepareAgentConnection(attempt, agentID, true)
		if result.Connected {
			return nil
		}
		if err == nil {
			err = errors.New(result.Error)
		}
		var connectionFailure *ProjectConnectionError
		if errors.As(err, &connectionFailure) {
			return err
		}
		return &ProjectConnectionError{Cause: err, HostKey: result.HostKey}
	}, func(failure error) {
		engine.reportConnectionRetry(agentID, failure)
		// Drop stale SSH/readiness receipts, not the VM's persistent disk. A
		// later attempt must validate a fresh connection and VM generation.
		engine.releaseConnection(agentID)
	})
}

func (engine *Engine) reportConnectionRetry(agentID string, failure error) {
	phase := "retrying_connection"
	if waitingForPool(failure) {
		phase = "waiting_pool"
	}
	engine.setRunState(agentID, phase, failure)
}

func (engine *Engine) releaseConnection(agentID string) {
	engine.mu.Lock()
	entry := engine.connections[agentID]
	engine.mu.Unlock()

	if entry == nil {
		engine.Remote.Release(agentID)
		return
	}

	entry.mutex.Lock()
	defer entry.mutex.Unlock()
	engine.releaseConnectionLocked(agentID, entry)
}

// Caller owns entry.mutex; keep the state/lease release atomic with the
// snapshot comparison used by concurrent readiness validation.
func (engine *Engine) releaseConnectionLocked(agentID string, entry *agentConnection) {
	if entry.expiry != nil {
		entry.expiry.Stop()
	}

	if entry.connection != nil {
		entry.connection.Close()
		entry.connection = nil
	}
	entry.sourcesKey = ""
	entry.ready = nil

	engine.Remote.Release(agentID)
}

func (engine *Engine) canReuseConnection(
	ctx context.Context,
	cached *agentConnection,
	projectKey, machineID string,
) bool {
	if cached.projectKey != projectKey || cached.machine.ID != machineID {
		return false
	}

	configured, err := engine.Remote.Connector.Machine(machineID)
	if err != nil || JSON(configured) != JSON(cached.machine) {
		return false
	}

	if err := engine.Remote.Connector.VerifyTrust(cached.connection); err != nil {
		return false
	}

	if err := cached.connection.Ping(ctx); err != nil {
		return false
	}

	return remote.CheckAvailability(ctx, cached.connection, cached.machine) == nil
}
