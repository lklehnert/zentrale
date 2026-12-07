package agent

import (
	"context"
	"errors"
	"slices"

	"github.com/lklehnert/zentrale/domain"
)

const (
	recentProjectMessageLimit  = 24
	recentProjectTokenLimit    = 12_000
	maximumRecentProjectTokens = 48_000
)

type projectPromptKey struct{}

type projectPrompt struct {
	start int
	limit int // Smaller input budget after an explicit context-limit rejection.

	workspaceMachine            string
	workspaceRevision           uint64
	workspaceInstructions       string
	workspaceInstructionsLoaded bool

	observationAnchors []string
	wire               map[string]*projectWireMetadata
	wireBytes          int
}

// Keep a diagnostic next to the results that produced it. Removing it from
// the middle of the next request would invalidate the provider's prefix.
func (prompt *projectPrompt) withObservations(messages []domain.Message) []domain.Message {
	if prompt == nil || len(prompt.observationAnchors) == 0 {
		return messages
	}
	result := make([]domain.Message, 0, len(messages)+len(prompt.observationAnchors))
	for _, message := range messages {
		result = append(result, message)
		if message.Role == "tool" && slices.Contains(prompt.observationAnchors, message.ID) {
			result = append(result, domain.Message{Role: "context", Content: projectObservationNotice})
		}
	}
	return result
}

func (engine *Engine) prepareProjectContext(ctx context.Context, agent domain.Agent, configuration inferenceConfig, overhead int) (domain.Agent, []domain.Message, error) {
	floor, err := engine.loadContextFloor(agent.ID)
	if err != nil {
		return agent, nil, err
	}
	transcript, err := engine.Store.ProjectHistory(ctx, agent.ID, floor, recentProjectMessageLimit, agent.Role == "subagent")
	if err != nil {
		return agent, nil, err
	}
	recentOffset := transcript.Total - len(transcript.Recent)
	agent, wireStart, err := engine.ensureInferenceScope(ctx, agent, configuration, transcript.Recent, recentOffset)
	if err != nil {
		return agent, nil, err
	}
	for index := range min(max(0, wireStart-recentOffset), len(transcript.Recent)) {
		transcript.Recent[index].Wire = ""
	}
	nativeWire, err := engine.loadNativeContext(&agent, configuration)
	if err != nil {
		return agent, nil, err
	}
	snapshots, err := engine.captureRuntimeContext(ctx, agent, transcript.Recent)
	if err != nil {
		return agent, nil, err
	}

	recent := transcript.Recent[min(max(0, floor-recentOffset), len(transcript.Recent)):]
	history := append(transcript.EarlierInstructions, recent...)
	offset := transcript.Total - len(history)
	start := min(max(len(transcript.EarlierInstructions), agent.ContextStart-offset), len(history))
	prompt, _ := ctx.Value(projectPromptKey{}).(*projectPrompt)
	messages, err := recentProjectContext(agent, history, start, snapshots, nativeWire, configuration.Model.ContextWindow, overhead, offset, prompt)
	return agent, messages, err
}

// Project agents see current state and a bounded live tail. Older observations
// remain addressable through thread_history and tool_output.
func recentProjectContext(
	agent domain.Agent,
	history []domain.Message,
	start int,
	snapshots []domain.RuntimeContext,
	nativeWire string,
	window, overhead, offset int,
	prompt *projectPrompt,
) ([]domain.Message, error) {
	prompt.retainRecentWire(history, nativeWire)
	snapshots = projectRuntimeForModel(snapshots, window)
	checkpoint := taskSourceContext(agent.TaskSources)
	if prompt != nil && prompt.workspaceInstructions != "" {
		checkpoint = append(checkpoint, domain.Message{Role: "context", Content: prompt.workspaceInstructions})
	}
	if nativeWire != "" {
		checkpoint = append(checkpoint, domain.Message{Role: "context", Wire: nativeWire})
	}
	if agent.Summary != "" {
		checkpoint = append(checkpoint, domain.Message{
			Role: "context", Content: "Existing thread checkpoint (fallible summary):\n" + agent.Summary,
		})
	}

	budget := window*70/100 - overhead
	if prompt != nil && prompt.limit > 0 {
		budget = min(budget, prompt.limit)
	}
	budget -= estimateMessageTokens(checkpoint, prompt)
	recentBudget := min(max(recentProjectTokenLimit, window/8), maximumRecentProjectTokens)
	initialMessages := recentProjectMessageLimit
	if prompt != nil {
		// Leave room for appending new rounds within the same message cap.
		initialMessages = recentProjectMessageLimit * 2 / 3
	}
	first := max(start, len(history)-initialMessages)
	reusing := prompt != nil && prompt.start >= offset+start && prompt.start <= offset+len(history) &&
		len(history)+offset-prompt.start <= recentProjectMessageLimit
	if reusing {
		first = prompt.start - offset
	}

	latestRound := len(history)
	for index := len(history) - 1; index >= max(start, len(history)-recentProjectMessageLimit); index-- {
		if history[index].Role == "assistant" {
			latestRound = index
			// User input can arrive between calls and results. Keep that
			// whole batch when deciding whether to reserve room.
			break
		}
		if history[index].Role == "user" && latestRound == len(history) {
			latestRound = index
		}
	}
	if !reusing {
		first = min(first, latestRound)
	}
	headroom := max(0, min(recentBudget, budget)/4)
	rotating := false
	for boundary := first; boundary <= len(history); boundary++ {
		recentLimit, viewLimit := recentBudget, budget
		if prompt != nil && rotating && boundary < latestRound {
			// Once a prefix has to change, leave room for several further
			// rounds. The newest round can still use the full budget.
			if latestRound < len(history) && history[boundary].Role == "tool" {
				continue
			}
			recentLimit -= headroom
			viewLimit -= headroom
		}
		recent := modelHistory(history[boundary:], window)
		if estimateMessageTokens(recent, prompt) > recentLimit {
			rotating = true
			continue
		}
		view := runtimeContextView(history, recent, boundary, snapshots)
		view = prompt.withObservations(restoreConversationBoundaryWithCalls(view, prompt.callIdentities))
		cost := estimateMessageTokens(view, prompt)
		if cost > viewLimit {
			rotating = true
			continue
		}

		// Keep authoritative input as whole records, even when a long tool
		// exchange has pushed the user's request outside the recent window.
		instructionBudget := min(window/5, recentProjectTokenLimit, budget-cost)
		originals := retainedInstructions(history, agent.Role, boundary, instructionBudget)
		if agent.Role == "subagent" {
			// Parent assignments remain task data and keep their original role.
			for _, anchor := range contextAnchors(history, agent.Role, boundary) {
				if isAgentCoordination(anchor) {
					originals = append(originals, anchor)
				}
			}
		}
		if cost+estimateMessageTokens(originals, prompt) > budget {
			continue
		}
		if prompt != nil {
			prompt.start = offset + boundary
		}
		return append(append(checkpoint, originals...), view...), nil
	}

	return nil, errors.New("current notes, instructions or checkpoint exceed the usable model context; use a larger-context model")
}
