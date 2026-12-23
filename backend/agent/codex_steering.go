package agent

import (
	"context"
	"database/sql"
	"errors"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

func (turn *codexTurnProjection) steer(ctx context.Context, turnID string) error {
	engine, agentID := turn.engine, turn.record.ID
	engine.configMu.Lock()
	inputs, err := engine.Store.AgentInputs(agentID)
	engine.mu.Lock()
	revision := engine.inputRevisions[agentID]
	engine.mu.Unlock()
	engine.configMu.Unlock()
	if err != nil {
		return err
	}

	for _, input := range inputs {
		if input.Mode != "steer" || input.Status != "pending" || input.Continuation {
			continue
		}
		content, err := engine.codexInput(ctx, turn.record, []domain.AgentInput{input})
		if err != nil {
			// Leave the receipt pending for normal turn preparation.
			return ctx.Err()
		}
		message, claimed, err := engine.claimSteeringInput(ctx, &input)
		if err != nil {
			return err
		}
		if !claimed {
			continue
		}
		err = turn.client.Call(ctx, "turn/steer", map[string]any{
			"threadId": turn.threadID, "expectedTurnId": turnID,
			"clientUserMessageId": input.ID, "input": content,
		}, nil)
		var rejected *codexproxy.RPCError
		if errors.As(err, &rejected) && rejected.Code == -32600 {
			// The turn may have ended while input was being prepared. Codex
			// rejected the admission, so the existing worker can send it next.
			engine.configMu.Lock()
			input.Status, input.DeliveredAt = "pending", time.Time{}
			restore := engine.Store.ChangeResources(
				[]datastore.ResourceWrite{agentInputWrite(agentID, input)},
				[]datastore.ResourceDelete{{Kind: "message", ID: message.ID}},
			)
			engine.configMu.Unlock()
			return restore
		}
		engine.Emit("message", agentID, message)
		engine.Emit("input", agentID, nil)
		if err != nil {
			// An unconfirmed dispatch may already be in Codex history.
			return err
		}
		turn.steered = true
		if permission := turn.humanizerInputPermission(input); permission != humanizerUnspecified {
			turn.humanizerPermission = permission
		}
		turn.inputIDs = append(turn.inputIDs, input.ID)
		engine.configMu.Lock()
		goalUpdates, err := engine.goalInputWrites(agentID, []string{input.ID})
		if err == nil && len(goalUpdates) != 0 {
			err = engine.Store.SaveResources(goalUpdates)
		}
		if err == nil {
			err = engine.clearPolicyHandovers(agentID)
		}
		engine.configMu.Unlock()
		if err != nil {
			return err
		}
		if len(goalUpdates) != 0 {
			engine.Emit("goal", agentID, nil)
		}
	}
	turn.inputRevision = revision
	return nil
}

func (engine *Engine) claimSteeringInput(ctx context.Context, input *domain.AgentInput) (domain.Message, bool, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if err := ctx.Err(); err != nil {
		return domain.Message{}, false, err
	}
	if err := engine.Store.Load("agent_input", input.ID, input); err != nil {
		return domain.Message{}, false, err
	}
	if input.Status != "pending" {
		return domain.Message{}, false, nil
	}
	var existing domain.Message
	if err := engine.Store.Load("message", input.ID, &existing); !errors.Is(err, sql.ErrNoRows) {
		if err == nil {
			err = errors.New("this input ID already belongs to a message")
		}
		return domain.Message{}, false, err
	}
	// Preserve the original user message if the process dies after dispatch.
	// Neither RPC I/O nor attachment preparation holds the configuration lock.
	input.Status, input.DeliveredAt, input.AwaitingCodex = "active", time.Now().UTC(), false
	message := userInputMessage(*input)
	err := engine.Store.SaveResources([]datastore.ResourceWrite{
		agentInputWrite(input.AgentID, *input),
		{Kind: "message", ID: message.ID, Parent: input.AgentID, Value: message},
	})
	return message, err == nil, err
}
