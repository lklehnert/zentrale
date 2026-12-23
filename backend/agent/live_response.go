package agent

import (
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"github.com/lklehnert/zentrale/domain"
)

const (
	responseFrameInterval    = 35 * time.Millisecond
	reasoningFrameInterval   = 100 * time.Millisecond
	reasoningPreviewBytes    = 480
	reasoningPreviewLifetime = 4 * time.Second
)

type liveResponseKey struct {
	agentID   string
	reasoning bool
	preview   bool
}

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
	kind := "response"
	if response.Preview {
		// Older clients would interpret an ordinary response as Markdown.
		kind = "response_preview"
	}
	return domain.Event{
		Type:      kind,
		AgentID:   response.AgentID,
		Data:      JSON(response),
		CreatedAt: time.Now().UTC(),
	}
}

func (engine *Engine) publishResponse(state, update domain.LiveResponse, finished bool) {
	engine.mu.Lock()
	defer engine.mu.Unlock()

	key := liveResponseKey{state.AgentID, state.Reasoning != "", state.Preview}
	if state.Preview && state.Revision > 0 && engine.liveResponses[key].ID != state.ID {
		return
	}
	if finished {
		delete(engine.liveResponses, key)
	} else {
		engine.liveResponses[key] = state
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

func (engine *Engine) beginResponse(agentID, messageID, reasoning string) *responseWriter {
	return engine.newResponse(agentID, messageID, reasoning, false)
}

func (engine *Engine) beginChatPreview(agentID string) (func(string), func()) {
	writer := engine.newResponse(agentID, NewID(), "", true)
	return writer.append, func() { writer.finish("discarded", "") }
}

func (engine *Engine) newResponse(agentID, messageID, reasoning string, preview bool) *responseWriter {
	writer := &responseWriter{
		engine: engine,
		state: domain.LiveResponse{
			ID:        messageID,
			AgentID:   agentID,
			Status:    "running",
			Snapshot:  true,
			Reasoning: reasoning,
			Preview:   preview,
			CreatedAt: time.Now().UTC(),
		},
	}

	if reasoning == "" {
		engine.publishResponse(writer.state, writer.state, false)
	}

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

	interval := responseFrameInterval
	if writer.state.Reasoning != "" {
		interval = reasoningFrameInterval
		preview := reasoningPreviewTail(writer.pending.String() + text)
		writer.pending.Reset()
		writer.pending.WriteString(preview)
	} else {
		writer.text.WriteString(text)
		writer.pending.WriteString(text)
	}

	if writer.timer == nil {
		writer.timer = time.AfterFunc(interval, writer.flush)
	}
}

func reasoningPreviewTail(text string) string {
	if len(text) <= reasoningPreviewBytes {
		return text
	}
	start := len(text) - reasoningPreviewBytes + len("…")
	for !utf8.RuneStart(text[start]) {
		start++
	}
	return "…" + text[start:]
}

func (writer *responseWriter) flush() {
	writer.mutex.Lock()
	defer writer.mutex.Unlock()

	writer.timer = nil

	if writer.closed || writer.pending.Len() == 0 {
		return
	}

	writer.state.Revision++
	if writer.state.Reasoning != "" {
		writer.state.CreatedAt = time.Now().UTC()
		writer.state.Text = writer.pending.String()
		writer.engine.publishResponse(writer.state, writer.state, false)
		return
	}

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

	if writer.state.Preview {
		writer.state.Text = ""
	} else if status == "completed" {
		writer.state.Text = finalText
	}

	writer.engine.publishResponse(writer.state, writer.state, true)
}
