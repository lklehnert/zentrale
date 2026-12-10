package agent

import (
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

func (engine *Engine) approvalRoot(record domain.Agent) (domain.Agent, error) {
	root := record
	seen := map[string]bool{}
	for root.ParentID != "" {
		if seen[root.ID] {
			return domain.Agent{}, errors.New("cyclic instruction lineage")
		}
		seen[root.ID] = true
		var parent domain.Agent
		if err := engine.Store.Load("agent", root.ParentID, &parent); err != nil {
			return domain.Agent{}, err
		}
		if parent.ProjectID != record.ProjectID || parent.ChatOwnerID != record.ChatOwnerID {
			return domain.Agent{}, errors.New("instruction lineage crosses project scope")
		}
		root = parent
	}
	if root.Role != "main" {
		return domain.Agent{}, errors.New("instruction lineage has no main agent")
	}
	return root, nil
}
