package agent

import (
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

// Always resolve from persisted family ownership, never a child-supplied
// approver reference. This also fails closed for unmigrated/corrupt children.
func (engine *Engine) familyApprover(record domain.Agent) (domain.Agent, error) {
	root, err := engine.approvalRoot(record)
	if err != nil {
		return domain.Agent{}, err
	}
	var approver domain.Agent
	if err := engine.Store.Load("agent", root.ApproverID, &approver); err != nil {
		return domain.Agent{}, err
	}
	if approver.Role != "approver" || approver.ParentID != root.ID || approver.ProjectID != root.ProjectID || approver.ChatOwnerID != root.ChatOwnerID {
		return domain.Agent{}, errors.New("invalid shared family approver")
	}
	return approver, nil
}
