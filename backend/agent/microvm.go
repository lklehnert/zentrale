package agent

import (
	"errors"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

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
