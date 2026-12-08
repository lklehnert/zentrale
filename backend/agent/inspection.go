package agent

import (
	"context"
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

func (engine *Engine) Inspect(
	ctx context.Context,
	agentRecord domain.Agent,
	action string,
	args map[string]any,
) (any, error) {
	switch action {
	case "instructions":
		return engine.approvalInstructions(agentRecord)
	case "goal":
		return engine.CurrentGoal(agentRecord.ID)
	case "storage_quota":
		return engine.storageQuota(ctx, agentRecord, args)
	case "resource_list":
		project, err := engine.project(agentRecord)
		if err != nil {
			return nil, err
		}

		return engine.Remote.ResourceState(project)
	case "history":
		id := stringArg(args, "agentId")
		if id == "" {
			id = agentRecord.ID
		}

		var target domain.Agent
		if err := engine.Store.Load("agent", id, &target); err != nil {
			return nil, err
		}

		if target.ProjectID != agentRecord.ProjectID {
			return nil, errors.New("history is outside project")
		}

		return engine.messageHistoryPage(target, args)
	case "grants":
		return []any{}, nil
	case "job_poll":
		return engine.inspectJob(ctx, agentRecord.ID, args)
	case workspaceInspectionAction:
		return engine.workspaceSnapshot(ctx, agentRecord, args)
	case "read_file":
		return engine.file(ctx, agentRecord, action, args)
	default:
		return nil, errors.New("unknown read-only inspection")
	}
}
