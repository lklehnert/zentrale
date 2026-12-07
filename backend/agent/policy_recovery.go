package agent

import (
	"database/sql"
	"errors"
	"log/slog"
	"time"
)

// Existing conversations may still have the clarification state that was
// written by the old agent engine. The Codex runtime starts from a new input.
const (
	policyHandoverResource = "policy_handover_ledger"
	maxPolicyHandovers     = 2
)

type policyHandoverRecord struct {
	AgentID   string    `json:"agentId"`
	Attempts  int       `json:"attempts"`
	UpdatedAt time.Time `json:"updatedAt"`
}

func (engine *Engine) policyHandovers(agentID string) (policyHandoverRecord, error) {
	record := policyHandoverRecord{AgentID: agentID}
	err := engine.Store.Load(policyHandoverResource, agentID, &record)
	if errors.Is(err, sql.ErrNoRows) {
		return policyHandoverRecord{AgentID: agentID}, nil
	}

	return record, err
}

// policyHandoverBudgetSpent reports whether automatic recovery must give way to
// an explicit user clarification. Unknown state fails closed.
func (engine *Engine) policyHandoverBudgetSpent(agentID string) bool {
	record, err := engine.policyHandovers(agentID)
	if err != nil {
		slog.Warn("load policy handover budget", "agent", agentID, "error", err)
		return true
	}

	return record.Attempts >= maxPolicyHandovers
}

func (engine *Engine) clearPolicyHandovers(agentID string) error {
	return engine.Store.Remove(policyHandoverResource, agentID)
}
