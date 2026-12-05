package agent

import (
	"context"
	"crypto/sha256"
	"errors"
	"fmt"
	"log/slog"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

type inferencePrefix struct {
	id                 string
	configuration      [32]byte
	messages           [][32]byte
	projectStart       int
	observationAnchors []string
	model              domain.ModelChoice
}

func (engine *Engine) newProjectPrompt(agentID string, model domain.ModelChoice) *projectPrompt {
	engine.inferenceMu.Lock()
	defer engine.inferenceMu.Unlock()
	if previous, found := engine.inferencePrefixes[agentID+":main"]; found && previous.model == model {
		return &projectPrompt{start: previous.projectStart, observationAnchors: slices.Clone(previous.observationAnchors)}
	}
	return &projectPrompt{start: -1}
}

// Installation-wide requests use a destination chosen in global settings rather
// than a conversation model, so per-scope model presets do not apply to them.
func installationWideDestination(purpose string) bool {
	return purpose == "humanizer" || purpose == "policy_handover"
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
		// Admit the inference against the current selection before reserving usage.
		// A change after admission takes effect at the next request boundary.
		if snapshot, ok := ctx.Value(conversationModelSnapshotKey{}).(conversationModelSnapshot); ok &&
			snapshot.agentID == agentID && snapshot.choice != agentModelChoice(record) {
			return providers.Result{}, errConversationModelChanged
		}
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

	settle, err := engine.reserveInferenceUsage(ctx, record, purpose, &request, boundsOutput)
	if err != nil {
		return providers.Result{}, err
	}
	settled := false
	if settle != nil {
		defer func() { settle(settled) }()
	}
	if err := engine.admitSamplingRequest(ctx, request.SingleAttempt); err != nil {
		return providers.Result{}, err
	}

	started := time.Now()
	trace := domain.InferenceTrace{ID: NewID(), AgentID: agentID, ProviderID: request.Config.ID, ModelID: request.Model.ID,
		Purpose: purpose, ReasoningLevel: request.ReasoningLevel, CreatedAt: started.UTC(), MessageCount: len(request.Messages), Attempts: []domain.InferenceAttempt{},
		EstimatedSystemTokens: (len(request.System) + 3) / 4, EstimatedToolTokens: (len(JSON(request.Tools)) + 3) / 4}
	account := request.Config.Credential
	if request.Config.OAuth != nil {
		account = request.Config.OAuth.AccountID
		if account == "" {
			account = request.Config.OAuth.AccessToken
		}
	}
	prefix := inferencePrefix{id: trace.ID, projectStart: -1, configuration: sha256.Sum256([]byte(JSON([]any{
		request.Config.ID, request.Config.BaseURL, request.Config.AuthMode, request.Config.ResponsesTransport, request.Config.PromptCacheMode, account, request.Model.ID,
		request.ReasoningLevel, request.System, request.Tools, request.OutputSchema,
	})))}
	var prompt *projectPrompt
	if purpose == "main" {
		prompt, _ = ctx.Value(projectPromptKey{}).(*projectPrompt)
		if prompt != nil {
			prefix.projectStart = prompt.start
			prefix.observationAnchors = slices.Clone(prompt.observationAnchors)
			prefix.model = domain.ModelChoice{ProviderID: request.Config.ID, ModelID: request.Model.ID, ReasoningLevel: request.ReasoningLevel}
		}
	}
	for _, message := range request.Messages {
		prefix.messages = append(prefix.messages, sha256.Sum256([]byte(JSON([]any{message.Role, message.Content, message.Wire, message.CallID, message.ToolName, message.Attachments}))))
		if message.Role == "context" && message.Content == projectObservationNotice {
			trace.RepeatedToolObservation = true
		}
		cost := estimateMessageTokens([]domain.Message{message}, prompt)
		if message.Role == "context" && strings.HasPrefix(message.Content, "Harness runtime") {
			trace.EstimatedRuntimeTokens += cost
		} else {
			trace.EstimatedConversationTokens += cost
		}
	}
	engine.inferenceMu.Lock()
	if engine.inferencePrefixes == nil {
		engine.inferencePrefixes = map[string]inferencePrefix{}
	}
	key := agentID + ":" + purpose
	previous, found := engine.inferencePrefixes[key]
	trace.PrefixChange = "first_request"
	if found {
		trace.PreviousTraceID = previous.id
		trace.PrefixChange = "configuration_changed"
		if previous.configuration == prefix.configuration {
			for trace.SharedMessages < min(len(previous.messages), len(prefix.messages)) && previous.messages[trace.SharedMessages] == prefix.messages[trace.SharedMessages] {
				trace.SharedMessages++
			}
			trace.PrefixChange = "message_changed"
			if trace.SharedMessages == len(previous.messages) {
				trace.PrefixChange = "append_only"
			} else if len(prefix.messages) < len(previous.messages) && trace.SharedMessages == len(prefix.messages) {
				trace.PrefixChange = "window_shortened"
			}
		}
	}
	if len(engine.inferencePrefixes) >= 256 {
		for old := range engine.inferencePrefixes {
			delete(engine.inferencePrefixes, old)
			break
		}
	}
	engine.inferencePrefixes[key] = prefix
	engine.inferenceMu.Unlock()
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
	if err == nil || result.UsageKnown || result.Cost != nil || result.Text != "" || result.Wire != "" {
		configuration := inferenceConfig{Provider: request.Config, Model: request.Model}
		usage := inferenceUsage(record, configuration, result, request.Messages, inferencePromptEstimate(request))
		if saveError := engine.persistInferenceUsage(record, usage); saveError != nil {
			return result, errors.Join(err, fmt.Errorf("record inference usage: %w", saveError))
		}
	}
	settled = true

	return result, err
}
