package agent

import (
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func (engine *Engine) listAll(kind string, parent *string, fields ...string) ([]map[string]any, error) {
	result := []map[string]any{}
	for offset := 0; ; offset += 500 {
		rows, err := engine.Store.ListFields(kind, parent, 500, offset, fields)
		if err != nil {
			return nil, err
		}

		result = append(result, rows...)

		if len(rows) < 500 {
			return result, nil
		}
	}
}

func (engine *Engine) Emit(kind, agentID string, value any) {
	event, err := engine.Store.AppendEvent(kind, agentID, JSON(value))
	if err != nil {
		return
	}

	engine.mu.Lock()
	defer engine.mu.Unlock()

	for ch := range engine.subscribers {
		select {
		case ch <- event:
		default:
			close(ch)
			delete(engine.subscribers, ch)
		}
	}
}

func (engine *Engine) Subscribe() (chan domain.Event, func()) {
	engine.mu.Lock()
	ch := make(chan domain.Event, 129+len(engine.liveResponses))
	// Reconnecting clients first discard stale drafts, then receive the current
	// snapshots. Registration and snapshots share the same lock as live updates.
	ch <- domain.Event{Type: "response_reset"}

	for _, response := range engine.liveResponses {
		if response.Reasoning != "" && time.Since(response.CreatedAt) >= reasoningPreviewLifetime {
			continue
		}
		ch <- liveResponseEvent(response)
	}

	engine.subscribers[ch] = true
	engine.mu.Unlock()

	return ch, func() {
		engine.mu.Lock()
		defer engine.mu.Unlock()

		if engine.subscribers[ch] {
			delete(engine.subscribers, ch)
			close(ch)
		}
	}
}

func (engine *Engine) saveAgent(agentRecord domain.Agent) error {
	if err := engine.Store.Save("agent", agentRecord.ID, agentRecord.ProjectID, agentRecord); err != nil {
		return err
	}

	engine.Emit("agent", agentRecord.ID, agentRecord)

	return nil
}

// Update only the fields owned by this operation. Network or model work may
// finish after the user has changed another part of the agent's configuration.
func (engine *Engine) patchAgent(agentID string, fields map[string]any) error {
	if err := engine.Store.Patch("agent", agentID, fields); err != nil {
		return err
	}
	engine.Emit("agent", agentID, nil)
	return nil
}

func (engine *Engine) persistMessage(message domain.Message) error {
	agentID := message.AgentID
	if err := engine.Store.Save("message", message.ID, agentID, message); err != nil {
		return err
	}

	engine.Emit("message", agentID, message)

	return nil
}
