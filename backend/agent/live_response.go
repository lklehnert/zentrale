package agent

import (
	"strings"
	"sync"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

const responseFrameInterval = 35 * time.Millisecond

type responseWriter struct {
	engine   *Engine
	mutex    sync.Mutex
	state    domain.LiveResponse
	text     strings.Builder
	pending  strings.Builder
	timer    *time.Timer
	closed   bool
	retrying bool
}

func liveResponseEvent(response domain.LiveResponse) domain.Event {
	return domain.Event{
		Type:      "response",
		AgentID:   response.AgentID,
		Data:      JSON(response),
		CreatedAt: time.Now().UTC(),
	}
}

func (engine *Engine) publishResponse(state, update domain.LiveResponse, finished bool) {
	engine.mu.Lock()
	defer engine.mu.Unlock()

	if finished {
		delete(engine.liveResponses, state.AgentID)
	} else {
		engine.liveResponses[state.AgentID] = state
	}

	event := liveResponseEvent(update)

	for channel := range engine.subscribers {
		select {
		case channel <- event:
		default:
			close(channel)
			delete(engine.subscribers, channel)
		}
	}
}

func (engine *Engine) beginResponse(agentID, messageID string) *responseWriter {
	writer := &responseWriter{
		engine: engine,
		state: domain.LiveResponse{
			ID:        messageID,
			AgentID:   agentID,
			Status:    "running",
			Snapshot:  true,
			CreatedAt: time.Now().UTC(),
		},
	}

	engine.publishResponse(writer.state, writer.state, false)

	return writer
}

func (writer *responseWriter) append(text string) {
	if text == "" {
		return
	}

	writer.mutex.Lock()
	defer writer.mutex.Unlock()

	if writer.closed {
		return
	}

	if writer.retrying {
		writer.retrying = false
		writer.engine.setRunState(writer.state.AgentID, "model", nil)
	}

	writer.text.WriteString(text)
	writer.pending.WriteString(text)

	if writer.timer == nil {
		writer.timer = time.AfterFunc(responseFrameInterval, writer.flush)
	}
}

func (writer *responseWriter) flush() {
	writer.mutex.Lock()
	defer writer.mutex.Unlock()

	writer.timer = nil

	if writer.closed || writer.pending.Len() == 0 {
		return
	}

	writer.state.Revision++
	writer.state.Text = writer.text.String()
	update := writer.state
	update.Text, update.Delta, update.Snapshot = "", writer.pending.String(), false
	writer.pending.Reset()
	writer.engine.publishResponse(writer.state, update, false)
}

func (writer *responseWriter) finish(status, finalText string) {
	writer.mutex.Lock()
	defer writer.mutex.Unlock()

	writer.closed = true

	if writer.timer != nil {
		writer.timer.Stop()
	}

	writer.state.Revision++
	writer.state.Status = status
	writer.state.Text = writer.text.String()

	if status == "completed" {
		writer.state.Text = finalText
	}

	writer.engine.publishResponse(writer.state, writer.state, true)
}
