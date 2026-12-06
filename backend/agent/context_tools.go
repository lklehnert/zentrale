package agent

import (
	"context"

	"github.com/lklehnert/zentrale/domain"
)

func (engine *Engine) requestContextCompaction(ctx context.Context, agentRecord domain.Agent) (any, error) {
	// Reload current state so tools from the same inference cannot undo compaction.
	if err := engine.Store.Load("agent", agentRecord.ID, &agentRecord); err != nil {
		return nil, err
	}

	configuration, err := engine.inferenceConfiguration(ctx, agentRecord)
	if err != nil {
		return nil, err
	}

	_, _, err = engine.prepareContext(ctx, agentRecord, configuration, true)
	return true, err
}
