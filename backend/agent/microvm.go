package agent

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func (engine *Engine) microVMTool(ctx context.Context, agentRecord domain.Agent, action string) (any, error) {
	releaseEnvironment := engine.useEnvironment(agentRecord.ID)
	defer releaseEnvironment()
	if action == "microvm_reset" {
		return nil, errors.New("VM reset is a user action in the project menu")
	}

	connection, machine, project, err := engine.connect(ctx, agentRecord)
	if err != nil {
		return nil, err
	}
	defer connection.Close()

	result, err := engine.manageVM(ctx, connection, machine, strings.TrimPrefix(action, "microvm_"), remote.Execution{
		AgentID:   agentRecord.ID,
		ProjectID: project.ID,

		Workspace:          project.Directory,
		TemporaryDirectory: engine.environmentTemporaryDirectory(agentRecord.ID),
	})
	if err == nil && action == "microvm_reset" {
		engine.invalidate(agentRecord.ID)
	}

	return result, err
}

// Called with the VM lifecycle lock held. A new command cannot pass staging
// between this check and reset; already prepared commands hold a preparation pin.
func (engine *Engine) prepareEnvironmentReset(agentID string) error {
	owner, err := engine.vmOwner(agentID)
	if err != nil {
		return err
	}
	family, err := engine.agentFamily(owner)
	if err != nil {
		return err
	}
	children := make(map[string]bool, len(family))
	for id := range family {
		if id != agentID {
			children[id] = true
		}
	}
	if engine.agentsAreBusy(children) {
		return errors.New("stop project agents and running jobs before resetting the shared environment")
	}

	engine.mu.Lock()
	busy := engine.preparing[agentID] > 1 // The reset request itself holds one pin.
	for _, running := range engine.jobs {
		running.mu.Lock()
		busy = busy || family[running.job.AgentID]
		running.mu.Unlock()
	}
	engine.mu.Unlock()
	if busy {
		return errors.New("stop running jobs and wait for command preparation before resetting the shared environment")
	}

	if err := engine.Editors.StopProject(owner.ProjectID); err != nil {
		return err
	}
	for id := range family {
		engine.closeMCPServers(id)
	}
	return nil
}

// Remember each actual host used by the project, including during pool failover.
// Conversation deletion preserves shared VMs; project deletion cleans them up.
type microVMRecord struct {
	AgentID   string `json:"agentId"`
	ProjectID string `json:"projectId"`
	MachineID string `json:"machineId"`
	Workspace string `json:"workspace"`
}

func (engine *Engine) rememberMicroVM(
	agentRecord domain.Agent,
	machine domain.Machine,
	project domain.Project,
	sandbox string,
) error {
	if sandbox != remote.SandboxMicroVM || machine.MicroVMCommand != "" {
		return nil
	}
	owner, err := engine.vmOwner(agentRecord.ID)
	if err != nil {
		return err
	}

	return engine.Store.Save("microvm", owner.ID+":"+machine.ID, project.ID, microVMRecord{
		AgentID:   owner.ID,
		ProjectID: project.ID,
		MachineID: machine.ID,
		Workspace: project.Directory,
	})
}

func (engine *Engine) removeAgentMicroVMs(agentID string) error {
	return engine.manageAgentMicroVMs(context.Background(), agentID, "remove")
}

func (engine *Engine) manageAgentMicroVMs(ctx context.Context, agentID, action string) error {
	records, err := engine.listAll("microvm", &agentID)
	if err != nil {
		return err
	}

	for _, record := range records {
		machineID := stringArg(record, "machineId")
		operation := engine.vmOperation(agentID, machineID)
		if err := operation.Lock(ctx); err != nil {
			return err
		}
		ctx, cancel := context.WithTimeout(ctx, 30*time.Second)
		connection, err := engine.Remote.Connector.Dial(ctx, machineID)
		if err != nil {
			cancel()
			operation.Unlock()
			return fmt.Errorf("%s VM on %s: %w", action, machineID, err)
		}

		machine, err := engine.Remote.Connector.Machine(machineID)
		if err == nil {
			_, err = remote.ManageMicroVM(ctx, connection, machine, action, remote.Execution{
				AgentID:   agentID,
				ProjectID: stringArg(record, "projectId"),

				Workspace:          stringArg(record, "workspace"),
				TemporaryDirectory: engine.environmentTemporaryDirectory(agentID),
			})
		}

		connection.Close()
		cancel()
		if err == nil {
			operation.stopped = action == "stop" || action == "remove"
		}
		operation.Unlock()

		if err != nil {
			return fmt.Errorf("%s VM on %s: %w", action, machineID, err)
		}
	}

	return nil
}
