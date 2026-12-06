package agent

import (
	"context"
	"fmt"
	"reflect"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestProjectContextUsesCurrentRuntimeStateAndPreservesAuditHistory(t *testing.T) {
	engine, agent := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Fatal("context preparation unexpectedly called a model")
		return providers.Result{}, nil
	}))

	_ = engine.appendMessage(agent.ID, "user", "Keep existing work.", "", "", "")
	configuration := inferenceConfig{Model: domain.LanguageModel{ContextWindow: 128000}}
	_, first, err := engine.prepareContext(context.Background(), agent, configuration, false)
	if err != nil {
		t.Fatal(err)
	}

	system, _ := freeHandSurface(agent)
	_, err = engine.updatePlan(
		agent,
		map[string]any{
			"plan": []any{
				map[string]any{
					"step":   "Verify the change",
					"status": "in_progress",
				},
			},
		},
	)
	if err != nil {
		t.Fatal(err)
	}

	_, second, err := engine.prepareContext(context.Background(), agent, configuration, false)
	currentSystem, _ := freeHandSurface(agent)
	if err != nil ||
		currentSystem != system ||
		len(second) != len(first)+1 ||
		!reflect.DeepEqual(first, second[:len(first)]) ||
		!strings.Contains(second[len(first)].Content, "Verify the change") {
		t.Fatal("runtime change lost the current snapshot or changed the recent messages", err)
	}

	_, again, err := engine.prepareContext(context.Background(), agent, configuration, false)
	if err != nil || !reflect.DeepEqual(second, again) {
		t.Fatal("unchanged state created duplicate snapshots", err)
	}

	history, _ := engine.loadHistory(agent.ID)
	if len(history) != 1 || history[0].Role != "user" {
		t.Fatal("runtime metadata leaked into the visible transcript")
	}
	snapshots, err := engine.listAll("runtime_context", &agent.ID)
	if err != nil || len(snapshots) != 2 {
		t.Fatal("runtime audit snapshots were lost", err)
	}
}

func TestProjectContextKeepsNotesAndRecentToolResultsWithSelectiveHistory(t *testing.T) {
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Fatal("preparing routine project context called a summarization model")
		return providers.Result{}, nil
	}))
	saveMessage := func(role, content, wire, callID, toolName string) {
		t.Helper()
		if err := engine.appendMessage(record.ID, role, content, wire, callID, toolName); err != nil {
			t.Fatal(err)
		}
	}

	saveMessage("user", "Keep the checkpoint intact.", "", "", "")
	saveMessage("assistant", "Archive marker: checksum 891.", "", "", "")
	for index := range recentProjectMessageLimit + 4 {
		saveMessage("assistant", fmt.Sprintf("Old observation %02d", index), "", "", "")
	}
	saveMessage("assistant", strings.Repeat("Oversized observation. ", 2_500), "", "", "")
	saveMessage("user", "Current correction: inspect the build log.", "", "", "")
	call := responseCalls(providers.Call{ID: "recent-call", Name: "read_file", Arguments: map[string]any{"path": "log.txt"}})
	saveMessage("assistant", "", call.Wire, "", "")
	saveMessage("tool", "Build passed at the latest checkpoint.", "", "recent-call", "read_file")

	for index := range 10 {
		if _, err := engine.note(record, "note_save", map[string]any{
			"title": fmt.Sprintf("Note %d", index), "content": fmt.Sprintf("Full note body %d.", index),
		}); err != nil {
			t.Fatal(err)
		}
	}
	const window, overhead = 8192, 1200
	configuration := inferenceConfig{Model: domain.LanguageModel{ContextWindow: window}}
	prepared, messages, err := engine.prepareContext(t.Context(), record, configuration, false, overhead)
	if err != nil {
		t.Fatal(err)
	}
	if prepared.ContextStart != record.ContextStart || estimatedMessageTokens(messages)+overhead > window*70/100 {
		t.Fatal("routine inference moved the persisted boundary or exceeded the prompt budget")
	}
	encoded := JSON(messages)
	for index := range 10 {
		if !strings.Contains(encoded, fmt.Sprintf("Full note body %d.", index)) {
			t.Fatalf("note %d missing from prompt", index)
		}
	}
	if !strings.Contains(encoded, "Keep the checkpoint intact.") || !strings.Contains(encoded, "Current correction: inspect the build log.") ||
		strings.Contains(encoded, "Archive marker") || strings.Contains(encoded, "Old observation 00") ||
		strings.Contains(encoded, "Oversized observation") ||
		messages[len(messages)-2].Wire != call.Wire || messages[len(messages)-1].CallID != "recent-call" {
		t.Fatal("recent context omitted required inputs or carried older observations")
	}
	found, err := engine.threadHistory(record, map[string]any{"search": "checksum 891", "limit": 1})
	if err != nil || !strings.Contains(JSON(found), "Archive marker: checksum 891.") {
		t.Fatal("older observations cannot be retrieved selectively", err)
	}
}

func TestProjectContextKeepsConsecutiveLargeToolResultsOnLargeModels(t *testing.T) {
	agent := domain.Agent{ID: "agent", Role: "main"}
	instruction := domain.Message{ID: "original", Role: "user", Content: "Resolve the project issue."}
	history := []domain.Message{instruction, {Role: "assistant", Content: "Older observation."}}
	outputSizes := []int{8000, 13000, 6400, 16000, 4800, 10400, 7200, 11600, 15900, 7300, 8200, 11000}
	for index, size := range outputSizes {
		id := fmt.Sprintf("read-%d", index)
		call := responseCalls(providers.Call{ID: id, Name: "read_file", Arguments: map[string]any{"path": "source.go"}})
		history = append(history,
			domain.Message{Role: "assistant", Wire: call.Wire},
			domain.Message{Role: "tool", CallID: id, ToolName: "read_file", Content: strings.Repeat("x", size)},
		)
	}
	const window, overhead = 1_000_000, 8_000
	messages, err := recentProjectContext(agent, history, 0, nil, "", window, overhead, 0, nil)
	if err != nil {
		t.Fatal(err)
	}
	if len(messages) != 1+len(outputSizes)*2 || !reflect.DeepEqual(messages[0], instruction) ||
		!reflect.DeepEqual(messages[1:], history[2:]) {
		t.Fatalf("expected the original instruction and all %d recent call/result pairs, got %d messages", len(outputSizes), len(messages))
	}
	if estimatedMessageTokens(messages) > maximumRecentProjectTokens || estimatedMessageTokens(messages)+overhead > window*70/100 {
		t.Fatal("recent tool results exceeded the prompt budget")
	}
}

func TestProjectContextKeepsToolResultsTogetherAcrossRuntimeUpdates(t *testing.T) {
	calls := responseCalls(
		providers.Call{ID: "first", Name: "read_file"},
		providers.Call{ID: "second", Name: "read_file"},
	)
	history := []domain.Message{
		{Role: "assistant", Wire: calls.Wire},
		{ID: "page-one", Role: "tool", CallID: "first", Content: "First result"},
		{ID: "page-two", Role: "tool", CallID: "second", Content: "Second result"},
	}
	snapshots := []domain.RuntimeContext{{ID: "update", AfterID: "page-one", Content: "Updated notes"}}
	view, err := recentProjectContext(domain.Agent{}, history, 0, snapshots, "", 128_000, 1_000, 0, nil)
	if err != nil || len(view) != 4 || view[1].CallID != "first" || view[2].CallID != "second" || view[3].Content != "Updated notes" {
		t.Fatalf("runtime update split a native tool result batch: %v, %v", view, err)
	}
}

func TestProjectContextPreservesProviderPrefixAcrossToolRoundsAndNoteUpdates(t *testing.T) {
	engine, agent := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Fatal("routine context preparation called a model")
		return providers.Result{}, nil
	}))
	appendMessage := func(role, content string) {
		t.Helper()
		if err := engine.appendMessage(agent.ID, role, content, "", "", ""); err != nil {
			t.Fatal(err)
		}
	}
	appendMessage("user", "Keep this original instruction.")
	for index := range recentProjectMessageLimit + 12 {
		appendMessage("assistant", fmt.Sprintf("Stored observation %d", index))
	}
	ctx := context.WithValue(t.Context(), projectPromptKey{}, &projectPrompt{start: -1})
	configuration := inferenceConfig{Model: domain.LanguageModel{ContextWindow: 128_000}}
	_, first, err := engine.prepareContext(ctx, agent, configuration, false, 1_000)
	if err != nil {
		t.Fatal(err)
	}
	for index := range 3 {
		appendMessage("assistant", fmt.Sprintf("Current change %d", index))
		if _, err := engine.note(agent, "note_save", map[string]any{"title": fmt.Sprintf("Note %d", index), "content": fmt.Sprintf("Current finding %d", index)}); err != nil {
			t.Fatal(err)
		}
		_, next, err := engine.prepareContext(ctx, agent, configuration, false, 1_000)
		if err != nil || len(next) <= len(first) || !reflect.DeepEqual(next[:len(first)], first) {
			t.Fatalf("round %d rewrote the cached prefix: %v", index, err)
		}
		if !strings.Contains(JSON(next[len(first):]), fmt.Sprintf("Current finding %d", index)) {
			t.Fatal("the current note was not sent")
		}
		first = next
	}
	for index := range recentProjectMessageLimit {
		appendMessage("assistant", fmt.Sprintf("New observation %d", index))
	}
	_, rotated, err := engine.prepareContext(ctx, agent, configuration, false, 1_000)
	if err != nil {
		t.Fatal(err)
	}
	encoded := JSON(rotated)
	if !strings.Contains(encoded, "Keep this original instruction.") || !strings.Contains(encoded, "Current finding 2") ||
		strings.Contains(encoded, "Stored observation") || !strings.Contains(encoded, "New observation 23") {
		t.Fatalf("rotation lost instructions, current notes or the latest observation: %v", err)
	}
}

func TestProjectContextLeavesRoomAfterTokenRollover(t *testing.T) {
	const window = 128000
	instruction := domain.Message{ID: "user", Role: "user", Content: "Verify the build and keep any failures."}
	history := []domain.Message{instruction}
	for range 6 {
		history = append(history, domain.Message{Role: "assistant", Content: "Earlier short observation"})
	}
	appendRound := func(size int) {
		id := fmt.Sprintf("call-%d", len(history))
		call := responseCalls(providers.Call{ID: id, Name: "read_file"})
		history = append(history, domain.Message{ID: id, Role: "assistant", Wire: call.Wire},
			domain.Message{ID: "result-" + id, Role: "tool", CallID: id, Content: strings.Repeat("x", size)})
	}
	prompt := &projectPrompt{start: -1}
	prepare := func() []domain.Message {
		t.Helper()
		view, err := recentProjectContext(domain.Agent{}, history, 0, nil, "", window, 1000, 0, prompt)
		if err != nil {
			t.Fatal(err)
		}
		return view
	}
	for range 4 {
		appendRound(13900)
	}
	before := prepare()
	appendRound(13900)
	rotated := prepare()
	if prompt.start == 0 || !reflect.DeepEqual(rotated[0], instruction) ||
		!reflect.DeepEqual(rotated[len(rotated)-2:], history[len(history)-2:]) ||
		estimatedMessageTokens(rotated) >= estimatedMessageTokens(before) {
		t.Fatal("rotation did not free room or lost the instruction or last tool batch")
	}
	for index := range 3 {
		appendRound(6000)
		next := prepare()
		if len(next) != len(rotated)+2 || !reflect.DeepEqual(next[:len(rotated)], rotated) {
			t.Fatalf("round %d after overflow rewrote the provider prefix", index)
		}
		rotated = next
	}
}

func TestProjectContextStartsAtNewestCompleteToolBatch(t *testing.T) {
	var calls []providers.Call
	var outputs []domain.Message
	for index := range 18 {
		id := fmt.Sprintf("call-%d", index)
		calls = append(calls, providers.Call{ID: id, Name: "read_file"})
		outputs = append(outputs, domain.Message{Role: "tool", CallID: id, ToolName: "read_file", Content: "Evidence"})
	}
	assistant := domain.Message{Role: "assistant", Wire: responseCalls(calls...).Wire}
	history := append([]domain.Message{{Role: "user", Content: "Review these files."}, assistant}, outputs...)
	view, err := recentProjectContext(domain.Agent{}, history, 0, nil, "", 128000, 1000, 0, &projectPrompt{start: -1})
	if err != nil || !reflect.DeepEqual(view, history) {
		t.Fatal("the initial cache window separated the newest results from their tool calls", err)
	}
}

func TestProjectSteeringAppendsToExistingModelPrefix(t *testing.T) {
	entered, resume := make(chan struct{}), make(chan struct{}, 1)
	defer close(resume)
	const steering = "Use the latest build output."
	var before []domain.Message
	var completed atomic.Bool
	engine, record := testEngine(t, providerFunction(func(ctx context.Context, request providers.Request) (providers.Result, error) {
		if before == nil {
			before = request.Messages
			close(entered)
			// A user instruction can interrupt inference. Return no
			// executable calls from the superseded request.
			select {
			case <-resume:
			case <-ctx.Done():
			}
			return providers.Result{Text: "Checking the build."}, nil
		}
		if len(request.Messages) <= len(before) || !reflect.DeepEqual(request.Messages[:len(before)], before) ||
			!strings.Contains(JSON(request.Messages[len(before):]), steering) {
			t.Error("steering did not append to the current provider prefix")
		}
		completed.Store(true)
		return providers.Result{Text: "Verified the latest build."}, nil
	}))
	for index := range 20 {
		if err := engine.appendMessage(record.ID, "assistant", fmt.Sprintf("Prior round %d", index), "", "", ""); err != nil {
			t.Fatal(err)
		}
	}
	if err := engine.Prompt(record.ID, "Verify the build."); err != nil {
		t.Fatal(err)
	}
	select {
	case <-entered:
	case <-time.After(5 * time.Second):
		t.Fatal("initial provider call did not start")
	}
	if _, err := engine.SubmitInput(record.ID, "prompt-cache-steering", steering, "steer"); err != nil {
		t.Fatal(err)
	}
	resume <- struct{}{}
	if finished := waitForAgent(t, engine, record.ID); finished.Error != "" || !completed.Load() {
		t.Fatalf("steered inference failed: %s", finished.Error)
	}
}

func TestProjectContextKeepsParentAssignmentOutsideTheRecentWindow(t *testing.T) {
	worker := domain.Agent{ID: "worker", Role: "subagent"}
	assignment := domain.Message{ID: "assignment", AgentID: worker.ID, Role: "event", Content: JSON(map[string]any{
		"kind": "agent_coordination", "origin": "parent_agent", "recipientAgentId": worker.ID, "text": "Inspect the build log.",
	})}
	history := []domain.Message{assignment}
	for range recentProjectMessageLimit {
		history = append(history, domain.Message{Role: "assistant", Content: "Progress observation."})
	}
	messages, err := recentProjectContext(worker, history, 0, nil, "", 16_000, 1_000, 0, nil)
	if err != nil || len(messages) != recentProjectMessageLimit+1 || !reflect.DeepEqual(messages[0], assignment) {
		t.Fatal("window lost the parent task or changed its role", err)
	}
}

func TestProjectInferenceRetriesContextLimitWithSmallerLocalHistory(t *testing.T) {
	for _, rejectAgain := range []bool{false, true} {
		t.Run(fmt.Sprint(rejectAgain), func(t *testing.T) {
			const request = "Continue the same project task."
			const diagnosis = "context_length_exceeded"
			var attempts atomic.Int32
			firstCost := 0
			engine, agent := testEngine(t, providerFunction(func(_ context.Context, input providers.Request) (providers.Result, error) {
				cost := estimatedMessageTokens(input.Messages)
				if attempts.Add(1) == 1 {
					firstCost = cost
					return providers.Result{}, &providers.HTTPError{Status: 400, Code: diagnosis}
				}
				if cost > firstCost*2/3 || !strings.Contains(JSON(input.Messages), request) {
					t.Fatalf("retry lost the task or did not reduce the conversation: %d → %d", firstCost, cost)
				}
				if rejectAgain {
					return providers.Result{}, &providers.HTTPError{Status: 400, Code: diagnosis}
				}
				return providers.Result{Text: "The task continued."}, nil
			}))
			for range 16 {
				if err := engine.appendMessage(agent.ID, "assistant", strings.Repeat("Older observation. ", 240), "", "", ""); err != nil {
					t.Fatal(err)
				}
			}
			if err := engine.Prompt(agent.ID, request); err != nil {
				t.Fatal(err)
			}
			finished := waitForAgent(t, engine, agent.ID)
			if attempts.Load() != 2 || (finished.Error != "") != rejectAgain {
				t.Fatalf("expected one recovery attempt, got %d. Agent error: %q", attempts.Load(), finished.Error)
			}
		})
	}
}

func TestProjectContextRetainsOriginalInstructionsWhenTheyFit(t *testing.T) {
	agent := domain.Agent{ID: "agent", Role: "main"}
	originals := make([]domain.Message, 21)
	for index := range originals {
		originals[index] = domain.Message{
			ID:      fmt.Sprintf("original-%d", index),
			Role:    "user",
			Content: fmt.Sprintf("Instruction %d: %s", index, strings.Repeat("Keep the shared data unchanged. ", 20)),
		}
	}
	history := append([]domain.Message(nil), originals...)
	for range recentProjectMessageLimit + 1 {
		history = append(history, domain.Message{Role: "assistant", Content: "Progress observation."})
	}
	const overhead = 1200
	for _, window := range []int{128000, 8192} {
		view, err := recentProjectContext(agent, history, 0, nil, "", window, overhead, 0, nil)
		if err != nil || estimatedMessageTokens(view)+overhead > window*70/100 {
			t.Fatalf("invalid project context for window %d: %v", window, err)
		}
		var retained []domain.Message
		for _, message := range view {
			if message.Role == "user" {
				retained = append(retained, message)
			}
		}
		notice := strings.Contains(JSON(view), "outside this context budget")
		if window == 128000 {
			if !reflect.DeepEqual(retained, originals) || notice {
				t.Fatal("original instructions that fit were left out of the prompt")
			}
		} else if len(retained) >= len(originals) || !notice ||
			len(retained) < 4 || retained[0].ID != originals[0].ID ||
			retained[len(retained)-1].ID != originals[len(originals)-1].ID {
			t.Fatal("small context lost required originals or discarded instructions that fit")
		}
	}
}

func TestRetainedInstructionsKeepQuestionAnswerPairsWhole(t *testing.T) {
	history := []domain.Message{{ID: "original", Role: "user", Content: "Initial request"}}
	pair := "Question: Delete production? Answer: NO. " + strings.Repeat("preserve production; ", 100)
	history = append(history, domain.Message{ID: "answer", Role: "user", Content: pair})

	for index := range 4 {
		history = append(history, domain.Message{
			ID:      fmt.Sprint(index),
			Role:    "user",
			Content: "New correction",
		})
	}

	view := retainedInstructions(history, "main", len(history), 30)
	if strings.Contains(JSON(view), "Question:") ||
		!strings.Contains(JSON(view), "outside this context budget") {
		t.Fatal("oversized original was cut into a partial grant", view)
	}

	view = retainedInstructions(history, "main", len(history), 4000)
	if !strings.Contains(JSON(view), pair) {
		t.Fatal("complete question and answer were not retained")
	}
}

func TestReviewerHistoryUsesAnIndependentBudgetWithoutSummaryCalls(t *testing.T) {
	messages := []domain.Message{}
	for index := range 30 {
		messages = append(messages,
			domain.Message{
				ID:   fmt.Sprint(index),
				Role: "event",
				Content: JSON(map[string]any{
					"action":      "exec",
					"mainAgentId": "main",
					"arguments":   map[string]any{"command": "ls"},

					"userInstructions": strings.Repeat("Do not delete files. ", 30),
				}),
			},
			domain.Message{Role: "assistant", Content: `{"allowed":true,"reason":"","blanket":false}`},
		)
	}

	view, err := budgetReviewHistory(messages, 2048, 500)
	if err != nil ||
		len(view) >= len(messages) ||
		view[len(view)-2].ID != messages[len(messages)-2].ID ||
		!strings.Contains(view[0].Content, strings.Repeat("Do not delete files. ", 30)) {
		t.Fatal("current review lost or older reviews unbounded", len(view), err)
	}

	if estimatedMessageTokens(view)+500 > 2048*70/100+100 {
		t.Fatal("review budget exceeded")
	}

	if len(messages) != 60 {
		t.Fatal("audit history changed")
	}

	if _, err := budgetReviewHistory(messages, 512, 500); err == nil {
		t.Fatal("oversized mandatory instructions silently dropped")
	}
}

func TestReviewerLoadsRecentGroupsAndPreservesTheAuditBoundary(t *testing.T) {
	engine, record := testEngine(t, nil)
	approver, err := engine.familyApprover(record)
	if err != nil {
		t.Fatal(err)
	}
	for group := range 24 {
		content := JSON(map[string]any{
			"mainAgentId": record.ID, "action": "exec",
			"arguments":        map[string]any{"command": fmt.Sprintf("review-group-%d-marker", group)},
			"userInstructions": "Preserve original user restrictions.",
		})
		if err := engine.appendMessage(approver.ID, "event", content, "", "", ""); err != nil {
			t.Fatal(err)
		}
		if err := engine.appendMessage(approver.ID, "assistant", `{"allowed":true}`, "", "", ""); err != nil {
			t.Fatal(err)
		}
	}
	history, offset, err := engine.Store.ReviewHistory(t.Context(), approver.ID, 1)
	if err != nil || offset != 46 || len(history) != 2 || history[0].Role != "event" {
		t.Fatalf("review window has offset %d, %d messages: %v", offset, len(history), err)
	}

	// Rotation stores an absolute boundary, which must not become relative to
	// the shorter window. The new review still needs the original instructions.
	approver.ContextStart = offset
	if err := engine.saveAgentContext(approver); err != nil {
		t.Fatal(err)
	}
	configuration, err := engine.inferenceConfiguration(context.Background(), approver)
	if err != nil {
		t.Fatal(err)
	}
	prepared, messages, err := engine.prepareContext(context.Background(), approver, configuration, false)
	view := JSON(messages)
	if err != nil || prepared.ContextStart != approver.ContextStart ||
		strings.Contains(view, "review-group-22-marker") || !strings.Contains(view, "review-group-23-marker") ||
		!strings.Contains(view, "Preserve original user restrictions.") {
		t.Fatalf("review window did not respect the saved boundary: %v", err)
	}
	fullHistory, err := engine.loadHistory(approver.ID)
	if err != nil || len(fullHistory) != offset+len(history) {
		t.Fatalf("original audit history was lost: %d messages, %v", len(fullHistory), err)
	}
}

type compactingProvider struct {
	providerFunction
	compact func(context.Context, providers.Request) (providers.Result, error)
}

func (provider compactingProvider) Compact(ctx context.Context, request providers.Request) (providers.Result, error) {
	return provider.compact(ctx, request)
}

func TestNativeCheckpointReplaySwitchAndUnsupportedFallback(t *testing.T) {
	compactions := 0
	provider := compactingProvider{
		providerFunction: func(context.Context, providers.Request) (providers.Result, error) {
			return providers.Result{
				Text:       "Portable state: preserve the checkpoint and finish testing.",
				UsageKnown: true,
			}, nil
		},
		compact: func(context.Context, providers.Request) (providers.Result, error) {
			compactions++
			return providers.Result{
				Wire:       `[{"type":"message","role":"user","content":"kept original"},{"type":"compaction","encrypted_content":"opaque-native-state"}]`,
				UsageKnown: true,
			}, nil
		},
	}

	engine, agent := testEngine(t, provider)
	_ = engine.appendMessage(agent.ID, "user", "Do not delete the checkpoint.", "", "", "")
	_ = engine.appendMessage(agent.ID, "assistant", strings.Repeat("Old inspection. ", 1200), "", "", "")
	configuration := inferenceConfig{
		Provider: domain.Provider{
			ID:   "one",
			Kind: "openai",
		},
		Model: domain.LanguageModel{
			ID:            "test",
			ContextWindow: 12000,
		},
	}

	compacted, messages, err := engine.prepareContext(context.Background(), agent, configuration, true)
	if err != nil || compactions != 1 || compacted.ContextStart != 2 || messages[0].Wire == "" {
		t.Fatal(compacted, err)
	}

	wire := messages[0].Wire
	_, replay, err := engine.prepareContext(context.Background(), compacted, configuration, false)
	if err != nil || replay[0].Wire != wire || compactions != 1 {
		t.Fatal("canonical checkpoint was rewritten", err)
	}

	configuration.Provider = domain.Provider{ID: "two", Kind: "anthropic"}
	engine.Provider = provider.providerFunction
	updated, portable, err := engine.prepareContext(context.Background(), compacted, configuration, true)
	if err != nil ||
		updated.Summary == "" ||
		strings.Contains(JSON(portable), "opaque-native-state") ||
		!strings.Contains(JSON(portable), "Do not delete") {
		t.Fatal("cross-provider recovery lost originals or leaked opaque state", updated, err)
	}

	engine.Provider = compactingProvider{
		providerFunction: provider.providerFunction,
		compact: func(context.Context, providers.Request) (providers.Result, error) {
			return providers.Result{}, providers.ErrCompactionUnsupported
		},
	}

	if _, _, err := engine.prepareContext(context.Background(), updated, configuration, true); err != nil {
		t.Fatal("unsupported compaction blocked portable recovery", err)
	}
}

func TestProjectModelSwitchResumesWithoutSummarizingTheTranscript(t *testing.T) {
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Fatal("switching a project model must not call a summarizer")
		return providers.Result{}, nil
	}))
	ctx := t.Context()
	previous := inferenceConfig{
		Provider: domain.Provider{ID: "router", Kind: "openrouter"},
		Model:    domain.LanguageModel{ID: "original", ContextWindow: 12000},
	}
	if _, _, err := engine.prepareContext(ctx, record, previous, false); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.note(record, "note_save", map[string]any{"title": "Checkpoint", "content": "Keep the saved test report."}); err != nil {
		t.Fatal(err)
	}
	if err := engine.appendMessage(record.ID, "user", "Finish the pending task.", "", "", ""); err != nil {
		t.Fatal(err)
	}
	for range recentProjectMessageLimit + 1 {
		if err := engine.appendMessage(record.ID, "assistant", "Old observation available through thread history.", "", "", ""); err != nil {
			t.Fatal(err)
		}
	}
	oldWire := `{"role":"assistant","reasoning_content":"previous-provider reasoning","tool_calls":[{"id":"old","function":{"name":"read_file","arguments":"{}"}}]}`
	if err := engine.appendMessage(record.ID, "assistant", "", oldWire, "", ""); err != nil {
		t.Fatal(err)
	}
	if err := engine.appendMessage(record.ID, "tool", "Latest completed inspection.", "", "old", "read_file"); err != nil {
		t.Fatal(err)
	}
	if err := engine.appendMessage(record.ID, "user", "Resume after the model switch.", "", "", ""); err != nil {
		t.Fatal(err)
	}
	stored, err := engine.loadHistory(record.ID)
	if err != nil {
		t.Fatal(err)
	}
	record.ContextStart = len(stored)
	checkpoint := nativeContext{AgentID: record.ID, Owner: nativeContextOwner(previous), Start: record.ContextStart, Wire: `"previous-provider checkpoint"`}
	if err := engine.Store.Save("native_context", record.ID, record.ID, checkpoint); err != nil {
		t.Fatal(err)
	}
	if err := engine.saveAgentContext(record); err != nil {
		t.Fatal(err)
	}

	next := inferenceConfig{
		Provider: domain.Provider{ID: "openai-api", Kind: "openai"},
		Model:    domain.LanguageModel{ID: "new-model", ContextWindow: 12000},
	}
	updated, view, err := engine.prepareContext(ctx, record, next, false)
	if err != nil {
		t.Fatal(err)
	}
	text := JSON(view)
	if len(view) >= len(stored) || strings.Contains(text, "previous-provider") || updated.ContextStart != 0 {
		t.Fatalf("destination saw stale or unbounded context: %+v", view)
	}
	for _, expected := range []string{"Finish the pending task.", "Keep the saved test report.", "Latest completed inspection.", "Resume after the model switch."} {
		if !strings.Contains(text, expected) {
			t.Fatalf("destination lost %q", expected)
		}
	}
	if audit, err := engine.loadHistory(record.ID); err != nil || len(audit) != len(stored) || audit[len(audit)-3].Wire != oldWire {
		t.Fatalf("stored transcript changed: %v", err)
	}

	newWire := responseCalls(providers.Call{ID: "new", Name: "read_file"}).Wire
	if err := engine.appendMessage(record.ID, "assistant", "", newWire, "", ""); err != nil {
		t.Fatal(err)
	}
	if err := engine.appendMessage(record.ID, "tool", "New inspection.", "", "new", "read_file"); err != nil {
		t.Fatal(err)
	}
	_, replay, err := engine.prepareContext(ctx, updated, next, false)
	if err != nil || len(replay) < 2 || replay[len(replay)-2].Wire != newWire || replay[len(replay)-1].CallID != "new" || strings.Contains(JSON(replay), "previous-provider") {
		t.Fatalf("current model tool pair or wire boundary lost on replay: %v", err)
	}
	if err := engine.appendMessage(record.ID, "user", "Keep this branch.", "", "", ""); err != nil {
		t.Fatal(err)
	}
	history, err := engine.loadHistory(record.ID)
	if err != nil {
		t.Fatal(err)
	}
	branch, err := engine.BranchConversation(ctx, domain.InitialUserID, record.ID, history[len(history)-1].ID, nil)
	if err != nil {
		t.Fatal(err)
	}
	_, branchView, err := engine.prepareContext(ctx, branch, next, false)
	branchText := JSON(branchView)
	if err != nil || strings.Contains(branchText, "previous-provider") || !strings.Contains(branchText, `"callId":"new"`) {
		t.Fatalf("branch lost the model wire boundary: %v", err)
	}
}

func TestProviderSwitchPreservesAnExplicitlyClearedContext(t *testing.T) {
	engine, agent := testEngine(t, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		if strings.Contains(JSON(request.Messages), "forgotten original") {
			t.Fatal("cleared history entered the destination compactor")
		}

		return providers.Result{Text: "Continue the new task.", UsageKnown: true}, nil
	}))

	_ = engine.appendMessage(agent.ID, "user", "forgotten original", "", "", "")
	configuration := inferenceConfig{
		Provider: domain.Provider{
			ID:   "one",
			Kind: "openai",
		},
		Model: domain.LanguageModel{
			ID:            "model",
			ContextWindow: 16000,
		},
	}
	if _, _, err := engine.prepareContext(context.Background(), agent, configuration, false); err != nil {
		t.Fatal(err)
	}

	// Conversations created before the context tools were removed can still have a saved boundary.
	if err := engine.Store.Save("context_boundary", agent.ID, "", map[string]any{"start": 1}); err != nil {
		t.Fatal(err)
	}

	_ = engine.appendMessage(agent.ID, "user", "new task", "", "", "")
	_ = engine.Store.Load("agent", agent.ID, &agent)
	configuration.Provider = domain.Provider{ID: "two", Kind: "gemini"}
	_, view, err := engine.prepareContext(context.Background(), agent, configuration, false)
	if err != nil ||
		strings.Contains(JSON(view), "forgotten original") ||
		!strings.Contains(JSON(view), "new task") {
		t.Fatal("cleared instructions reappeared", view, err)
	}
}

func TestRuntimeStateSurvivesAnOmittedHistoryAnchor(t *testing.T) {
	history := []domain.Message{{ID: "one"}, {ID: "omitted"}, {ID: "current"}}
	snapshots := []domain.RuntimeContext{
		{
			ID:      "initial",
			Content: "initial notes",
		},
		{
			ID:      "latest",
			AfterID: "omitted",
			Content: "current notes",
		},
	}

	view := runtimeContextView(history, []domain.Message{history[0], history[2]}, 0, snapshots)
	if !strings.Contains(JSON(view), "current notes") {
		t.Fatal("latest state disappeared with its omitted anchor")
	}
}

func TestPrivateInstructionRecoveryDoesNotReadOtherAgents(t *testing.T) {
	engine, agent := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Fatal("private instruction recovery contacted a model")
		return providers.Result{}, nil
	}))

	for _, id := range []string{agent.ID, "another-agent"} {
		instruction := domain.Message{ID: id, AgentID: id, Role: "user", Content: id + " instruction"}
		if err := engine.Store.Save("instruction", id, agent.ProjectID, instruction); err != nil {
			t.Fatal(err)
		}
	}

	rows, err := engine.ownInstructions(agent)
	if err != nil || len(rows) != 1 || stringArg(rows[0], "agentId") != agent.ID {
		t.Fatal("private tool crossed agent scope", rows, err)
	}
}
