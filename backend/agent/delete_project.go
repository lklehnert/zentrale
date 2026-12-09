package agent

import (
	"errors"
	"log/slog"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

// Called with configMu held to check workloads and commit removal of the
// project and agent entries. The background worker drains their history.
func (engine *Engine) deleteProject(id, operationID string) error {
	if err := engine.projectAvailableFor(id, operationID); err != nil {
		return err
	}
	agents, err := engine.Store.ProjectAgentIDs(id)
	if err != nil {
		return err
	}
	selected := make(map[string]bool, len(agents))
	for _, agentID := range agents {
		if engine.agentRemoving(agentID) {
			return errAgentRemoving
		}
		selected[agentID] = true
	}
	// Retain the existing safety contract for running agents/jobs. Check every
	// family before touching anything, rather than deleting idle families first.
	if engine.agentsAreBusy(selected) {
		return errors.New("stop the project agents and their jobs before removing it")
	}
	engine.mu.Lock()
	starting := engine.editorPreparing[id] > 0
	engine.mu.Unlock()
	if starting {
		return errors.New("the project editor is still starting; retry after it finishes")
	}
	if err := engine.Store.BeginProjectDeletion(id); err != nil {
		return err
	}
	engine.publishProjectOperation(id, domain.ProjectOperation{ID: NewID(), Kind: "delete", Phase: "cleanup", Active: true})
	engine.mu.Lock()
	for agentID := range selected {
		delete(engine.stopRequested, agentID)
	}
	engine.mu.Unlock()
	engine.scheduleRemovalCleanup(selected, id)
	engine.Emit("resources", "", map[string]string{"removedProject": id})
	engine.wakeDeletionCleanup()
	return nil
}

func (engine *Engine) wakeDeletionCleanup() {
	select {
	case engine.pendingDeletionWake <- struct{}{}:
	default:
	}
}

func (engine *Engine) purgeDeletedResources() {
	retry := time.NewTicker(5 * time.Second)
	defer retry.Stop()
	for {
		engine.purgeDeletedAgents()
		ids, err := engine.Store.PendingProjectDeletions(engine.ctx)
		if err != nil && engine.ctx.Err() == nil {
			slog.Warn("list pending project deletions", "error", err)
		}
		for _, id := range ids {
			operation := engine.ProjectOperation(id)
			if operation.Kind != "delete" || !operation.Active {
				operation = domain.ProjectOperation{ID: NewID(), Kind: "delete", Phase: "cleanup", Active: true}
				engine.publishProjectOperation(id, operation)
			}
			if err := engine.Store.PurgeDeletedProject(engine.ctx, id); err == nil {
				engine.publishProjectOperation(id, domain.ProjectOperation{})
			} else if engine.ctx.Err() == nil {
				slog.Warn("project deletion cleanup will retry", "project", id, "error", err)
			}
		}
		select {
		case <-engine.ctx.Done():
			return
		case <-engine.pendingDeletionWake:
		case <-retry.C:
		}
	}
}
