package agent

import "github.com/lklehnert/zentrale/domain"

type approvalRevision struct {
	Scope      uint64
	Delegation uint64
}

// Reuse is checked against the bytes' SHA-256 and instruction revision on every
// read. Keeping a remote watcher per grant added processes without strengthening
// that boundary; no file bytes reach an agent before the digest check.
func (engine *Engine) rememberReadGrant(agentRecord domain.Agent, filename, digest, machineID string, revision approvalRevision) {
	engine.mu.Lock()
	defer engine.mu.Unlock()
	if engine.ctx.Err() != nil || engine.approvalRevisionLocked(agentRecord) != revision {
		return
	}
	if engine.grants[agentRecord.ID] == nil {
		engine.grants[agentRecord.ID] = make(map[string]grant)
	}
	engine.grants[agentRecord.ID][filename] = grant{Path: filename, Hash: digest, MachineID: machineID, Revision: revision}
}

func (engine *Engine) invalidateInputGrants(record domain.Agent) {
	if record.Role != "subagent" {
		engine.invalidateProjectGrants(instructionScopeID(record))
		return
	}

	// A parent's message can narrow this child's assignment. It cannot change
	// the original task or invalidate a sibling's independent action review.
	engine.mu.Lock()
	defer engine.mu.Unlock()
	if engine.delegationRevisions == nil {
		engine.delegationRevisions = make(map[string]uint64)
	}
	engine.delegationRevisions[record.ID]++
	delete(engine.grants, record.ID)
}

func (engine *Engine) approvalRevision(record domain.Agent) approvalRevision {
	engine.mu.Lock()
	defer engine.mu.Unlock()
	return engine.approvalRevisionLocked(record)
}

func (engine *Engine) approvalRevisionLocked(record domain.Agent) approvalRevision {
	return approvalRevision{
		Scope: engine.instructionRevisions[instructionScopeID(record)], Delegation: engine.delegationRevisions[record.ID],
	}
}

func (engine *Engine) revokeReadGrant(agentID string, permission grant) {
	engine.mu.Lock()
	current, exists := engine.grants[agentID][permission.Path]
	revoked := exists && current == permission
	if revoked {
		delete(engine.grants[agentID], permission.Path)
	}
	engine.mu.Unlock()
	if revoked {
		engine.Emit("grant_revoked", agentID, map[string]string{"path": permission.Path})
	}
}

// User instructions can narrow permissions even when a file is unchanged.
func (engine *Engine) invalidateProjectGrants(projectID string) {
	engine.mu.Lock()
	engine.instructionRevisions[projectID]++
	engine.mu.Unlock()
	agents, err := engine.listAll("agent", &projectID)
	if err != nil {
		return
	}

	for _, agent := range agents {
		engine.invalidate(stringArg(agent, "id"))
	}
}

func (engine *Engine) instructionRevision(projectID string) uint64 {
	engine.mu.Lock()
	defer engine.mu.Unlock()

	return engine.instructionRevisions[projectID]
}
