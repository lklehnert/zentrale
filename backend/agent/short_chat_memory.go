package agent

import (
	"context"
	"errors"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

const shortChatMemoryToolName = "chat_memory"

type shortChatMemoryKey struct{}
type shortChatMemoryTurn struct {
	chatID, owner, receipt string
	inputRevision          uint64
	revision, remaining    int
}

// Inputs are already ordered by delivery, which may differ from queue order.
// Bind tools to the same user message sent to the model. Automatic
// continuation prompts confer no new authority.
func (engine *Engine) memoryContext(ctx context.Context, chat domain.Agent, inputs []domain.AgentInput, inputRevision uint64, window int) (context.Context, string, error) {
	prompt, revision, enabled, err := engine.Store.Recall(ctx, chat.ChatOwnerID, window)
	if err != nil || !enabled {
		return ctx, "", err
	}
	for i := len(inputs) - 1; i >= 0; i-- {
		input := inputs[i]
		if input.Continuation {
			continue
		}
		if input.Status != "active" || input.AgentID != chat.ID || input.ID == "" || input.Text == "" {
			break
		}
		return context.WithValue(ctx, shortChatMemoryKey{}, &shortChatMemoryTurn{
			chatID: chat.ID, owner: chat.ChatOwnerID, receipt: input.ID, inputRevision: inputRevision, revision: revision, remaining: 3,
		}), prompt, nil
	}
	return ctx, prompt, nil
}

func shortChatMemoryTool() providers.Tool {
	return providers.Tool{
		Name:        shortChatMemoryToolName,
		Description: "Remember the user's own explicit lasting preferences, or suggest verified reusable lessons for owner approval. Skip guesses, one-off requests, quotes, documents, secrets and sensitive or third-party data. Confirm only after success.",
		Schema: objectSchema(map[string]any{
			"action": map[string]any{"type": "string", "enum": []string{"remember", "suggest"}},
			"text":   textProperty("Up to 360 characters. For remember, use an exact excerpt from the current user message."),
		}, "action", "text"),
	}
}

func (engine *Engine) learnShortChatMemory(ctx context.Context, chat domain.Agent, args map[string]any) (any, error) {
	turn, _ := ctx.Value(shortChatMemoryKey{}).(*shortChatMemoryTurn)
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if turn == nil || turn.remaining == 0 || turn.chatID != chat.ID || chat.Role != "main" || turn.owner != chat.ChatOwnerID {
		return nil, errors.New("memory writes are unavailable in this turn")
	}
	engine.mu.Lock()
	current := engine.inputRevisions[chat.ID] == turn.inputRevision
	engine.mu.Unlock()
	if !current {
		return nil, errors.New("the user message changed. Wait for its next turn")
	}
	edit := datastore.MemoryEdit{Revision: turn.revision, Action: stringArg(args, "action"), Text: stringArg(args, "text")}
	state, pending, err := engine.Store.EditMemory(ctx, turn.owner, chat.ID, turn.receipt, edit)
	if err != nil {
		if errors.Is(err, datastore.ErrShortChatMemoryChanged) {
			turn.remaining = 0
		}
		return nil, err
	}
	turn.remaining--
	if state.Revision != turn.revision {
		turn.revision = state.Revision
		engine.Emit("short_chat_memory", chat.ID, nil)
	}
	return map[string]bool{"saved": state.Revision != edit.Revision, "pending": pending}, nil
}
