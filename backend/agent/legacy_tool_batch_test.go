package agent

import (
	"context"
	"errors"
	"sync/atomic"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func (engine *Engine) executeCalls(
	ctx context.Context,
	agentRecord domain.Agent,
	calls []providers.Call,
) error {
	ctx = context.WithValue(ctx, toolBatchKey{}, &atomic.Bool{})
	lastToolMessageID := ""
	for _, call := range calls {
		if err := ctx.Err(); err != nil {
			return err
		}

		messageID := NewID()
		callContext := context.WithValue(ctx, toolMessageIDKey{}, messageID)
		var result any
		var toolError error
		if toolBatchInterrupted(ctx) {
			toolError = errToolWaitInterrupted
		} else if agentRecord.ChatOwnerID != "" {
			result, toolError = engine.shortChatTool(callContext, agentRecord, call)
		} else {
			result, toolError = engine.dispatch(callContext, agentRecord, call)
		}
		changes, err := extractFileChanges(result)
		if err != nil {
			return err
		}

		var activities []domain.ToolActivity

		if values, ok := result.(map[string]any); ok && values["_activities"] != nil {
			if err := decode(JSON(values["_activities"]), &activities); err != nil {
				return err
			}

			delete(values, "_activities")
		}

		content := JSON(map[string]any{"result": result})

		if toolError != nil {
			content = JSON(map[string]any{"error": toolError.Error(), "result": result})
		}

		message := domain.Message{
			ID:      messageID,
			AgentID: agentRecord.ID,
			Role:    "tool",
			Content: content,

			CallID:    call.ID,
			ToolName:  call.Name,
			CreatedAt: time.Now().UTC(),
		}
		if delivery, ok := result.(domain.FileDelivery); ok && toolError == nil {
			message.Attachments = []domain.Attachment{delivery.Attachment}
		}

		if err := engine.persistMessage(message, changes, activities); err != nil {
			return err
		}
		lastToolMessageID = message.ID
		if len(changes) > 0 {
			resetProjectObservations(ctx)
		}

		var connectionFailure *ProjectConnectionError
		if errors.As(toolError, &connectionFailure) {
			if !retryablePreparationFailure(connectionFailure) {
				return toolError
			}
			// The failed call may already have had effects (including earlier
			// actions inside code_mode). Keep its recorded failure and repair only
			// the environment before starting the remaining, unexecuted calls.
			engine.releaseConnection(agentRecord.ID)
			if err := engine.requireConnection(ctx, agentRecord.ID); err != nil {
				return err
			}
		}
	}

	anchorProjectObservation(ctx, lastToolMessageID)
	return nil
}
