package agent

import (
	"context"
	"errors"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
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

func (engine *Engine) beginResponse(agentID string) *responseWriter {
	writer := &responseWriter{
		engine: engine,
		state: domain.LiveResponse{
			ID:        NewID(),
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

// Replace the transient draft atomically before a retried provider attempt.
// Never append a new generation to text from the timed-out generation.
func (writer *responseWriter) reset() {
	writer.mutex.Lock()
	defer writer.mutex.Unlock()
	if writer.closed {
		return
	}
	if writer.timer != nil {
		writer.timer.Stop()
		writer.timer = nil
	}
	writer.text.Reset()
	writer.pending.Reset()
	writer.state.Revision++
	writer.state.Text, writer.state.Delta, writer.state.Snapshot = "", "", true
	writer.retrying = true

	writer.engine.setRunState(writer.state.AgentID, "retrying_model", nil)
	writer.engine.publishResponse(writer.state, writer.state, false)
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

// Partial text is display-only. Only a successfully completed response becomes
// a message, with the same ID so the UI can replace its draft without duplication.
func (engine *Engine) completeVisible(
	ctx context.Context,
	agentID string,
	request providers.Request,
) (result providers.Result, message domain.Message, err error) {
	request.Messages, err = engine.prepareTurnAttachments(ctx, agentID, request.Messages)
	if err != nil {
		return result, message, err
	}
	images := projectImagesForAgent(ctx, agentID)
	if images != nil {
		request.Messages = images.attach(request.Messages)
	}

	var writer *responseWriter
	defer func() {
		if writer == nil {
			return
		}
		status := "completed"

		if err != nil {
			status = "failed"

			if errors.Is(err, context.Canceled) || errors.Is(err, errSamplingSteered) || ctx.Err() != nil {
				status = "interrupted"
			}
		}

		writer.finish(status, result.Text)
	}()

	singleAttempt := false
	complete := func(ctx context.Context, request providers.Request) (providers.Result, error) {
		singleAttempt = request.SingleAttempt
		if writer == nil {
			writer = engine.beginResponse(agentID)
		}
		onText := request.OnText
		request.OnText = func(text string) {
			writer.append(text)
			if onText != nil {
				onText(text)
			}
		}
		request.OnRetry = func(providers.Retry) { writer.reset() }
		result, err := engine.Provider.Complete(ctx, request)
		if err == nil && result.Truncated {
			err = &providers.ResponseError{Reason: "max_output_tokens"}
		}
		return result, err
	}
	result, err = engine.meteredInference(ctx, agentID, "main", request, true, complete)
	if providers.IsOutputLimitError(err) && engine.samplingSuperseded(ctx) {
		return result, message, errSamplingSteered
	}
	// Meter the failed generation before reserving another attempt. A quota
	// reservation may only be retried if the first attempt reported its usage.
	if ctx.Err() == nil && writer != nil && !request.SingleAttempt && !result.Refused &&
		(!singleAttempt || result.UsageKnown) && providers.IsOutputLimitError(err) {
		request.ReasoningLevel = engine.outputLimitRetryEffort(agentID, request)
		request.Messages = append(request.Messages, domain.Message{
			Role: "context", Content: "The previous generation reached its output limit. Continue the task with one focused next step. Keep text and tool arguments compact. For a longer deliverable, work in smaller sections and record progress before continuing.",
		})
		writer.reset()
		result, err = engine.meteredInference(ctx, agentID, "main", request, true, complete)
	}
	if err == nil {
		if engine.samplingSuperseded(ctx) {
			return result, message, errSamplingSteered
		}
		if images != nil {
			images.snapshots, images.total = nil, 0
		}
		message = domain.Message{
			ID:      writer.state.ID,
			AgentID: agentID,
			Role:    "assistant",

			Content:   result.Text,
			Wire:      result.Wire,
			CreatedAt: time.Now().UTC(),
		}
	}

	return result, message, err
}

func (engine *Engine) outputLimitRetryEffort(agentID string, request providers.Request) string {
	var candidates []string
	switch request.ReasoningLevel {
	case "xhigh":
		candidates = []string{"medium", "low", "minimal", "high"}
	case "high":
		candidates = []string{"medium", "low", "minimal"}
	case "medium":
		candidates = []string{"low", "minimal"}
	case "low":
		candidates = []string{"minimal"}
	default:
		return request.ReasoningLevel
	}

	var policy ModelPresetPolicy
	if request.Config.OwnerID == "" {
		var record domain.Agent
		if err := engine.Store.Load("agent", agentID, &record); err != nil {
			return request.ReasoningLevel
		}
		var err error
		policy, err = engine.storedModelPresetPolicy(modelScope(record))
		if err != nil {
			return request.ReasoningLevel
		}
	}
	for _, candidate := range candidates {
		if domain.ResolveModelReasoningLevel(request.Config.Kind, request.Model, candidate, "main") != candidate {
			continue
		}
		choice := domain.ModelChoice{ProviderID: request.Config.ID, ModelID: request.Model.ID, ReasoningLevel: candidate}
		if !policy.Configured || slices.Contains(policy.Presets, choice) {
			return candidate
		}
	}
	return request.ReasoningLevel
}
