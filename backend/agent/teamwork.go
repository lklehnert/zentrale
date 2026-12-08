package agent

import (
	"database/sql"
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

func (engine *Engine) CurrentTeamwork(agentID string) (*domain.Teamwork, error) {
	var member domain.Agent
	if err := engine.Store.Load("agent", agentID, &member); err != nil {
		return nil, err
	}

	root, err := engine.publicThreadRoot(member)
	if err != nil {
		return nil, err
	}

	var board domain.Teamwork
	if err := engine.Store.Load("teamwork", root.ID, &board); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return nil, nil
		}

		return nil, err
	}

	if board.AgentID != root.ID || board.ProjectID != root.ProjectID {
		return nil, errors.New("teamwork belongs to a different public thread")
	}

	return &board, nil
}
