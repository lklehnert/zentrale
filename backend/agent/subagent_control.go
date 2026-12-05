package agent

import (
	"context"
	"database/sql"
	"errors"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

type subagentStatus struct {
	ID      string `json:"id"`
	Name    string `json:"name"`
	Status  string `json:"status"`
	Type    string `json:"agentType,omitempty"`
	ModelID string `json:"modelId,omitempty"`
	Error   string `json:"error,omitempty"`
}

func summarizeSubagent(child domain.Agent) subagentStatus {
	failure, _ := outputPreview(child.Error, 256)
	return subagentStatus{ID: child.ID, Name: child.Name, Status: child.Status, Type: child.AgentType, ModelID: child.ModelID, Error: failure}
}

const maxActiveSubagents = 6

// Called under configMu before accepting a new model-driven activation.
func (engine *Engine) admitSubagent(parentID, projectID string) error {
	active, err := engine.Store.ActiveSubagentCount(parentID, projectID)
	if err != nil {
		return err
	}
	if active >= maxActiveSubagents {
		return errors.New("six project subagents are already active for this main agent; use wait_agent or reuse a running child")
	}
	return nil
}

func (engine *Engine) listSubagents(ctx context.Context, parent domain.Agent, args map[string]any) (any, error) {
	if !canManageSubagents(parent) {
		return nil, errors.New("only main agents may list their own project subagents")
	}
	limit, err := outputInteger(args, "limit", 12, 1, 50)
	if err != nil {
		return nil, err
	}
	offset, err := outputInteger(args, "offset", 0, 0, 1_000_000)
	if err != nil {
		return nil, err
	}

	children, err := engine.Store.DirectSubagents(ctx, parent.ID, parent.ProjectID, limit+1, offset)
	if err != nil {
		return nil, err
	}
	statuses := make([]subagentStatus, 0, min(len(children), limit))
	for _, child := range children[:min(len(children), limit)] {
		statuses = append(statuses, summarizeSubagent(child))
	}
	return map[string]any{"agents": statuses, "hasMore": len(children) > limit, "nextOffset": offset + len(statuses)}, nil
}

func (engine *Engine) waitForSubagents(ctx context.Context, parent domain.Agent, args map[string]any) (any, error) {
	if !canManageSubagents(parent) {
		return nil, errors.New("only main agents may wait for their own project subagents")
	}
	ids, err := stringsArg(args, "ids")
	if err != nil || len(ids) == 0 || len(ids) > 12 {
		return nil, errors.New("wait_agent needs 1–12 direct subagent IDs")
	}
	timeout, err := outputInteger(args, "timeout_ms", 30000, 1, 120000)
	if err != nil {
		return nil, err
	}
	mode := stringArg(args, "waitFor")
	if mode != "" && mode != "any" && mode != "all" {
		return nil, errors.New("waitFor must be any or all")
	}
	all := mode == "all"

	distinct := make(map[string]bool, len(ids))
	for _, id := range ids {
		if distinct[id] {
			return nil, errors.New("wait_agent IDs must be distinct")
		}
		distinct[id] = true
		if _, err := engine.directSubagent(parent, id); err != nil {
			return nil, err
		}
	}

	// Register before reading the initial states to avoid missing a transition
	// between the first read and the wait. Multiple changes coalesce.
	changed, steering, unsubscribe := engine.watchSubagents(parent.ID, ids)
	defer unsubscribe()
	timer := time.NewTimer(time.Duration(timeout) * time.Millisecond)
	defer timer.Stop()
	statuses := make([]subagentStatus, len(ids))
	timedOut := false

	for {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		completed := 0
		needsAttention := false
		for i, id := range ids {
			child, err := engine.directSubagent(parent, id)
			if errors.Is(err, sql.ErrNoRows) {
				statuses[i] = subagentStatus{ID: id, Status: "removed"}
				needsAttention = true
				continue
			}
			if err != nil {
				return nil, err
			}
			statuses[i] = summarizeSubagent(child)
			switch child.Status {
			case "idle":
				completed++
			case "running":
			default:
				needsAttention = true
			}
		}
		// A finish and a new instruction may arrive together. End the batch
		// at the wait so later calls see the steering before they can start.
		select {
		case <-steering:
			interruptToolBatchAtWait(ctx)
			return map[string]any{"agents": statuses, "interrupted": true}, nil
		default:
		}
		ready := needsAttention || completed == len(ids) || (!all && completed > 0)
		var reports []map[string]string
		if !all || ready || timedOut {
			reports = engine.consumePendingChildReports(parent.ID, ids)
		}
		if ready || len(reports) > 0 || timedOut {
			response := map[string]any{"agents": statuses, "timedOut": timedOut && !ready && len(reports) == 0}
			if len(reports) > 0 {
				response["reports"] = reports
			}
			return response, nil
		}

		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-engine.ctx.Done():
			return nil, engine.ctx.Err()
		case <-timer.C:
			timedOut = true
		case <-steering:
			interruptToolBatchAtWait(ctx)
			return map[string]any{"agents": statuses, "interrupted": true}, nil
		case <-changed:
		}
	}
}

func (engine *Engine) watchSubagents(parentID string, ids []string) (<-chan struct{}, <-chan struct{}, func()) {
	engine.mu.Lock()
	if engine.subagentWatches == nil {
		engine.subagentWatches = make(map[string]map[chan struct{}]struct{})
	}
	changed := make(chan struct{}, 1)
	for _, id := range ids {
		if engine.subagentWatches[id] == nil {
			engine.subagentWatches[id] = make(map[chan struct{}]struct{})
		}
		engine.subagentWatches[id][changed] = struct{}{}
	}
	steering := engine.wake[parentID]
	engine.mu.Unlock()
	return changed, steering, func() {
		engine.mu.Lock()
		defer engine.mu.Unlock()
		for _, id := range ids {
			delete(engine.subagentWatches[id], changed)
			if len(engine.subagentWatches[id]) == 0 {
				delete(engine.subagentWatches, id)
			}
		}
	}
}

func (engine *Engine) signalSubagentStatus(id string) {
	engine.mu.Lock()
	defer engine.mu.Unlock()
	engine.signalSubagentWatchLocked(id)
}

func (engine *Engine) signalSubagentReport(parentID, childID, messageID string) {
	engine.mu.Lock()
	defer engine.mu.Unlock()
	if engine.running[parentID] != nil || len(engine.subagentWatches[childID]) != 0 {
		if engine.pendingChildReports == nil {
			engine.pendingChildReports = make(map[string]map[string]string)
		}
		if engine.pendingChildReports[parentID] == nil {
			engine.pendingChildReports[parentID] = make(map[string]string)
		}
		engine.pendingChildReports[parentID][childID] = messageID
	}
	engine.signalSubagentWatchLocked(childID)
}

func (engine *Engine) signalSubagentWatchLocked(id string) {
	for watcher := range engine.subagentWatches[id] {
		select {
		case watcher <- struct{}{}:
		default:
		}
	}
}

func (engine *Engine) clearPendingChildReports(parentID string) {
	engine.mu.Lock()
	defer engine.mu.Unlock()
	delete(engine.pendingChildReports, parentID)
}

func (engine *Engine) consumePendingChildReports(parentID string, ids []string) []map[string]string {
	engine.mu.Lock()
	defer engine.mu.Unlock()
	pending := engine.pendingChildReports[parentID]
	var reports []map[string]string
	for _, id := range ids {
		if messageID := pending[id]; messageID != "" {
			reports = append(reports, map[string]string{"agentId": id, "messageId": messageID})
			delete(pending, id)
		}
	}
	return reports
}

func (engine *Engine) closeSubagent(parent domain.Agent, args map[string]any) (any, error) {
	child, err := engine.directSubagent(parent, stringArg(args, "agentId"))
	if err != nil {
		return nil, err
	}
	if err := engine.stopAgent(child.ID, "Stopped by the main agent", true); err != nil {
		return nil, err
	}
	return map[string]any{"agentId": child.ID, "stopRequested": true}, nil
}

func (engine *Engine) subagentStopForParent(childID string) (agentStopRecord, error) {
	stop, err := engine.agentStop(childID)
	if err == nil && stop.Requested && !stop.ByParent {
		err = errors.New("the user paused this subagent; wait for the user to resume it")
	}
	return stop, err
}

func (engine *Engine) resumeSubagent(parent domain.Agent, args map[string]any) (any, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	child, err := engine.directSubagent(parent, stringArg(args, "agentId"))
	if err != nil {
		return nil, err
	}
	stop, err := engine.subagentStopForParent(child.ID)
	if err != nil {
		return nil, err
	}
	if !stop.Requested {
		return map[string]any{"agentId": child.ID, "status": child.Status, "resumeRequested": false}, nil
	}
	if child.Status != "running" {
		if err := engine.admitSubagent(parent.ID, parent.ProjectID); err != nil {
			return nil, err
		}
	}
	if err := engine.resumeInputsLocked(child); err != nil {
		return nil, err
	}
	return map[string]any{"agentId": child.ID, "resumeRequested": true}, nil
}
