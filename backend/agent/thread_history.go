package agent

import (
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

// Public ancestry includes every depth of worker, but never private approvers,
// cycles or project-crossing links. It is read-only and grants no tool authority.
func (engine *Engine) publicThreadRoot(member domain.Agent) (domain.Agent, error) {
	projectID := member.ProjectID
	seen := map[string]bool{}

	for {
		if seen[member.ID] || member.ProjectID != projectID {
			return domain.Agent{}, errors.New("invalid public thread ancestry")
		}

		seen[member.ID] = true

		if member.ParentID == "" {
			if member.Role != "main" {
				return domain.Agent{}, errors.New("public thread must have a main agent")
			}

			return member, nil
		}

		if member.Role != "subagent" {
			return domain.Agent{}, errors.New("private agent is outside the public thread")
		}

		var parent domain.Agent
		if err := engine.Store.Load("agent", member.ParentID, &parent); err != nil {
			return domain.Agent{}, err
		}

		member = parent
	}
}

func (engine *Engine) threadMember(root domain.Agent, agentID string) (domain.Agent, error) {
	if agentID == "" {
		agentID = root.ID
	}

	var member domain.Agent
	if err := engine.Store.Load("agent", agentID, &member); err != nil {
		return member, err
	}

	if member.ProjectID != root.ProjectID || (member.Role != "main" && member.Role != "subagent") {
		return member, errors.New("agent is outside this public thread")
	}

	if member.ID == root.ID {
		return member, nil
	}

	if root.Role != "main" {
		return member, errors.New("workers can read only their own history")
	}

	ancestor, err := engine.publicThreadRoot(member)
	if err != nil {
		return member, err
	}

	if ancestor.ID != root.ID {
		return member, errors.New("agent is outside this public thread")
	}

	return member, nil
}
