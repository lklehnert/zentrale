package agent

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"sync"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

// Installation-wide requests use a destination chosen in global settings rather
// than a conversation model, so per-scope model presets do not apply to them.
func installationWideDestination(purpose string) bool {
	return purpose == "humanizer"
}

func (engine *Engine) completeModel(ctx context.Context, agentID, purpose string, request providers.Request) (providers.Result, error) {
	return engine.meteredInference(ctx, agentID, purpose, request, true, engine.Provider.Complete)
}

func (engine *Engine) traceInference(ctx context.Context, agentID, purpose string, request providers.Request, invoke func(context.Context, providers.Request) (providers.Result, error)) (providers.Result, error) {
	return engine.meteredInference(ctx, agentID, purpose, request, false, invoke)
}

func (engine *Engine) meteredInference(ctx context.Context, agentID, purpose string, request providers.Request, boundsOutput bool, invoke func(context.Context, providers.Request) (providers.Result, error)) (providers.Result, error) {
	if err := engine.requireApprovedModel(request.Config.ID, request.Model.ID); err != nil {
		return providers.Result{}, err
	}

	var record domain.Agent
	if agentID != "" {
		if err := engine.Store.Load("agent", agentID, &record); err != nil {
			return providers.Result{}, fmt.Errorf("load inference agent: %w", err)
		}
		record.ID = agentID
		if request.Config.OwnerID != "" {
			owner, err := engine.conversationOwner(record)
			if err != nil || owner != request.Config.OwnerID {
				return providers.Result{}, errors.New("model provider is not available in this conversation")
			}
		} else if !installationWideDestination(purpose) {
			choice := domain.ModelChoice{
				ProviderID: request.Config.ID, ModelID: request.Model.ID, ReasoningLevel: request.ReasoningLevel,
			}
			if err := engine.requireModelPreset(modelScope(record), choice); err != nil {
				return providers.Result{}, err
			}
		}
	}

	settle, err := engine.reserveInferenceUsage(ctx, record, &request, boundsOutput)
	if err != nil {
		return providers.Result{}, err
	}
	settled := false
	if settle != nil {
		defer func() { settle(settled) }()
	}
	if err := ctx.Err(); err != nil {
		return providers.Result{}, err
	}

	started := time.Now()
	trace := domain.InferenceTrace{ID: NewID(), AgentID: agentID, ProviderID: request.Config.ID, ModelID: request.Model.ID,
		Purpose: purpose, ReasoningLevel: request.ReasoningLevel, CreatedAt: started.UTC(), MessageCount: len(request.Messages), Attempts: []domain.InferenceAttempt{},
		EstimatedSystemTokens: (len(request.System) + 3) / 4}
	trace.EstimatedConversationTokens = estimatedMessageTokens(request.Messages)
	var mutex sync.Mutex
	ctx = providers.WithAttemptObserver(ctx, func(attempt domain.InferenceAttempt) {
		mutex.Lock()
		defer mutex.Unlock()
		attempt.Number = len(trace.Attempts) + 1
		trace.Attempts = append(trace.Attempts, attempt)
	})
	result, err := invoke(ctx, request)
	trace.DurationMillis = int(time.Since(started).Milliseconds())
	trace.Outcome = "completed"
	if err != nil {
		trace.Outcome = "failed"
		if ctx.Err() != nil {
			trace.Outcome = "canceled"
		}
	}
	trace.InputTokens, trace.OutputTokens, trace.CachedTokens = result.InputTokens, result.OutputTokens, result.CachedTokens
	trace.TokensKnown, trace.CacheReadKnown = result.UsageKnown, result.CacheReadKnown
	if saveError := engine.Store.Save("inference_trace", trace.ID, agentID, trace); saveError != nil {
		slog.Warn("save inference trace", "error", saveError)
	}
	result.TraceID, result.Purpose = trace.ID, purpose
	if err == nil || result.UsageKnown || result.Cost != nil || result.Text != "" {
		configuration := inferenceConfig{Provider: request.Config, Model: request.Model}
		usage := inferenceUsage(record, configuration, result, request.Messages, inferencePromptEstimate(request))
		if saveError := engine.persistInferenceUsage(record, usage); saveError != nil {
			return result, errors.Join(err, fmt.Errorf("record inference usage: %w", saveError))
		}
	}
	settled = true

	return result, err
}
