package agent

import (
	"context"
	"errors"
	"log/slog"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

var errAgentRemoving = errors.New("this agent is being removed")

func (engine *Engine) agentRemoving(agentID string) bool {
	_, removing := engine.agentsRemoving.Load(agentID)
	return removing
}

// Called while configMu is held. A main agent owns its descendants and private
// approvers; deleting one must never leave their history or jobs orphaned.
func (engine *Engine) agentRemovalTargets(agentID string) (map[string]bool, error) {
	var target domain.Agent
	if err := engine.Store.Load("agent", agentID, &target); err != nil {
		return nil, err
	}
	if engine.ProjectOperation(target.ProjectID).Active {
		return nil, errProjectOperationActive
	}

	if target.Role == "approver" {
		return nil, errors.New("remove the main agent to remove its approver")
	}

	selected, err := engine.agentFamily(target)
	if err != nil {
		return nil, err
	}
	for id := range selected {
		if engine.agentRemoving(id) {
			return nil, errAgentRemoving
		}
	}
	return selected, nil
}

func (engine *Engine) AgentRemovalBusy(agentID string) (bool, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	selected, err := engine.agentRemovalTargets(agentID)
	return err == nil && engine.agentsAreBusy(selected), err
}

func (engine *Engine) deleteAgent(agentID string, stopRunning bool) error {
	selected, err := engine.agentRemovalTargets(agentID)
	if err != nil {
		return err
	}
	if !stopRunning && engine.agentsAreBusy(selected) {
		return errors.New("stop the agent and its jobs before removing it")
	}
	ids := make([]string, 0, len(selected))
	for id := range selected {
		ids = append(ids, id)
	}
	// Recovery registers daemon jobs before serving mutations, so the live
	// registry supplies stop intent without touching any historical job rows.
	var stops []datastore.ResourceWrite
	var cancelJobs []context.CancelFunc
	engine.mu.Lock()
	for _, job := range engine.jobs {
		job.mu.Lock()
		if selected[job.job.AgentID] {
			stops = append(stops, jobStopWrite(job.job))
			cancelJobs = append(cancelJobs, job.cancel)
		}
		job.mu.Unlock()
	}
	engine.mu.Unlock()
	if err := engine.Store.BeginAgentDeletion(ids, stops); err != nil {
		return err
	}
	engine.mu.Lock()
	for id := range selected {
		engine.agentsRemoving.Store(id, true)
		if cancel := engine.running[id]; cancel != nil {
			cancel()
		}
	}
	engine.mu.Unlock()
	for _, cancel := range cancelJobs {
		cancel()
	}
	engine.Emit("resources", "", map[string]string{"removedAgent": agentID})
	engine.wakeDeletionCleanup()
	return nil
}

// StopAndDeleteAgent is the explicitly confirmed operation for running work.
func (engine *Engine) StopAndDeleteAgent(agentID string) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if err := engine.ctx.Err(); err != nil {
		return err
	}
	return engine.deleteAgent(agentID, true)
}

func (engine *Engine) purgeDeletedAgents() {
	ids, err := engine.Store.PendingAgentDeletions(engine.ctx)
	if err != nil && engine.ctx.Err() == nil {
		slog.Warn("list pending agent deletions", "error", err)
	}
	for _, id := range ids {
		if engine.ctx.Err() != nil {
			return
		}
		selected := map[string]bool{id: true}
		engine.configMu.Lock()
		busy := engine.agentsAreBusy(selected)
		engine.configMu.Unlock()
		if busy {
			continue
		}
		if err := engine.Store.PurgeDeletedAgent(engine.ctx, id); err != nil {
			if engine.ctx.Err() == nil {
				slog.Warn("agent deletion cleanup will retry", "agent", id, "error", err)
			}
			continue
		}
		engine.configMu.Lock()
		if engine.ctx.Err() == nil {
			engine.mu.Lock()
			delete(engine.stopRequested, id)
			delete(engine.inputRevisions, id)
			engine.mu.Unlock()
			engine.agentsRemoving.Delete(id)
			engine.scheduleRemovalCleanup(selected, "")
		}
		engine.configMu.Unlock()
	}
}

func (engine *Engine) removeAgentRecords(agentID string, selected map[string]bool) error {
	ids := make([]string, 0, len(selected))
	for id := range selected {
		ids = append(ids, id)
	}
	if err := engine.Store.RemoveAgents(ids); err != nil {
		return err
	}
	engine.mu.Lock()
	for id := range selected {
		delete(engine.stopRequested, id)
	}
	engine.mu.Unlock()
	engine.scheduleRemovalCleanup(selected, "")

	engine.Emit("resources", "", map[string]string{"removedAgent": agentID})
	return nil
}

// Register while configMu protects shutdown, then close only the removed
// resources outside that mutex. Logical deletion never waits for a remote host.
func (engine *Engine) scheduleRemovalCleanup(selected map[string]bool, projectID string) {
	previous := map[string]<-chan struct{}{}
	completed := map[string]chan struct{}{}
	engine.mu.Lock()
	if engine.connectionCleanup == nil {
		engine.connectionCleanup = map[string]<-chan struct{}{}
	}
	for id := range selected {
		previous[id] = engine.connectionCleanup[id]
		completed[id] = make(chan struct{})
		engine.connectionCleanup[id] = completed[id]
	}
	engine.mu.Unlock()
	engine.workers.Add(1)
	go func() {
		defer engine.workers.Done()
		if projectID != "" {
			_ = engine.Editors.StopProject(projectID)
		}
		for id := range selected {
			if wait := previous[id]; wait != nil {
				<-wait
			}

			engine.releaseConnection(id)
			engine.mu.Lock()
			delete(engine.connections, id)
			if engine.connectionCleanup[id] == completed[id] {
				delete(engine.connectionCleanup, id)
			}
			close(completed[id])
			engine.mu.Unlock()
		}
	}()
}

func (engine *Engine) agentsAreBusy(selected map[string]bool) bool {
	engine.mu.Lock()
	defer engine.mu.Unlock()

	for id := range selected {
		if engine.running[id] != nil || engine.preparing[id] > 0 {
			return true
		}
	}

	for _, running := range engine.jobs {
		running.mu.Lock()
		owned := selected[running.job.AgentID]
		running.mu.Unlock()

		if owned {
			return true
		}
	}

	return false
}
