package agent

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/codextest"
	"github.com/lklehnert/zentrale/providers"
)

func TestCodexExecutorNetworkIndependentOfProjectGitSource(t *testing.T) {
	t.Setenv("ZENTRALE_CODEX_GUEST_BINARY", "/usr/local/bin/codex-fixture")
	staged := make(chan bool, 1)
	shell := shellPeerHandler("/bin/sh", os.Environ())
	engine, record, project := vmExecutionTestEngine(t, nil, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		if !strings.Contains(command, "<zentrale-microvm>") {
			return shell(command, input, stdout, stderr)
		}
		command = strings.ReplaceAll(command, `'"'"'`, `'`)
		switch {
		case strings.Contains(command, " 'stage'"):
			var request struct{ Execution struct{ Network bool } }
			if err := json.NewDecoder(input).Decode(&request); err != nil {
				t.Error(err)
				return 1
			}
			staged <- request.Execution.Network
			fmt.Fprintln(stdout, "/tmp/test-vm/session/requests/12345678901234567890123456789012")
		case strings.Contains(command, " 'ensure'"), strings.Contains(command, " 'select'"):
			fmt.Fprintln(stdout, "microvm")
		}
		return 0
	})
	machine, err := engine.Remote.Connector.Machine(project.MachineIDs[0])
	if err != nil {
		t.Fatal(err)
	}
	check := func(readOnly, wantNetwork bool) {
		t.Helper()
		ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
		defer cancel()
		connection, err := engine.Remote.Connector.Dial(ctx, machine.ID)
		if err != nil {
			t.Fatal(err)
		}
		workspace, err := engine.startCodexExecutor(ctx, ctx, record, connection, machine, project, readOnly)
		if err != nil {
			t.Fatal(err)
		}
		defer workspace.close()
		if network := <-staged; network != wantNetwork || workspace.network != wantNetwork {
			t.Fatalf("read-only=%t: staged network=%t, Codex network=%t, want %t", readOnly, network, workspace.network, wantNetwork)
		}
		if readOnly {
			if workspace.sshTunnel != nil {
				t.Fatal("the read-only side workspace can open an outbound SSH stream")
			}
			return
		}
		for _, network := range []bool{false, true} {
			stream, err := workspace.sshTunnel(ctx, "true", network)
			if err != nil {
				t.Fatal(err)
			}
			defer stream.Close()
			if actual := <-staged; actual != network {
				t.Fatalf("guest process network=%t, want %t", actual, network)
			}
		}
	}
	check(false, true)
	source := domain.Source{ID: "git-source", ProjectID: project.ID, URL: "git@github.com:fixture/repo.git"}
	if err := engine.Store.Save("source", source.ID, project.ID, source); err != nil {
		t.Fatal(err)
	}
	check(false, true)
	check(true, true)
}

func TestCodexProjectsNativeToolSteps(t *testing.T) {
	engine, record := testEngine(t, nil)
	turn := &codexTurnProjection{
		engine: engine, record: record, threadID: "test-thread",
		running: true,
	}
	send := func(method, item string) {
		t.Helper()
		if err := turn.handle(t.Context(), codexproxy.Message{
			Method: method, Params: json.RawMessage(`{"threadId":"test-thread","turnId":"test-turn","item":` + item + `}`),
		}); err != nil {
			t.Fatal(err)
		}
	}
	send("item/started", `{"type":"webSearch","id":"search","query":""}`)
	started := readBranchMessages(t, engine, record.ID)
	if len(started) != 1 || started[0].Content != `{"status":"running"}` || started[0].ID != "codex-item:test-turn:search" {
		t.Fatalf("missing live search step: %+v", started)
	}
	send("item/completed", `{"type":"webSearch","id":"search","query":"Fixture query","results":[{"title":"Fixture result"}]}`)
	send("item/completed", `{"type":"webSearch","id":"fetch","action":{"type":"openPage","url":"https://example.test/"}}`)
	send("item/completed", `{"type":"commandExecution","id":"command","command":"git status","status":"completed","exitCode":0,"aggregatedOutput":"clean working tree"}`)
	send("item/started", `{"type":"imageView","id":"image","path":"preview.png"}`)
	send("item/completed", `{"type":"fileChange","id":"patch","changes":[{"path":"notes.txt","diff":"@@ -1 +1 @@\n-old\n+new"}],"status":"completed"}`)
	send("item/completed", `{"type":"plan","id":"plan","text":"Check the edited file."}`)
	turn.finishActivities()

	messages := readBranchMessages(t, engine, record.ID)
	if len(messages) != 6 || messages[0].ID != started[0].ID || !messages[0].CreatedAt.Equal(started[0].CreatedAt) ||
		messages[0].ToolName != "web_search" || !strings.Contains(messages[0].Wire, "Fixture query") ||
		!strings.Contains(messages[0].Content, "Fixture result") ||
		messages[1].ToolName != "web_read" || !strings.Contains(messages[1].Wire, "https://example.test/") ||
		messages[2].ToolName != "exec" || !strings.Contains(messages[2].Content, "clean working tree") ||
		messages[3].Content != `{"status":"interrupted"}` ||
		messages[4].ToolName != "apply_patch" || !strings.Contains(messages[4].Wire, "notes.txt") ||
		messages[5].ToolName != "update_plan" || !strings.Contains(messages[5].Content, "Check the edited file.") {
		t.Fatalf("unexpected native tool timeline: %+v", messages)
	}
}

func TestCodexReceivesActiveProjectGoalAsContext(t *testing.T) {
	engine, record := testEngine(t, nil)
	goal := domain.Goal{
		ID: NewID(), AgentID: record.ID, Status: "active", Objective: "Correct the remaining folds",
	}
	input := []domain.AgentInput{{Text: "Keep going"}}
	for _, status := range []string{"active", "paused"} {
		goal.Status = status
		if err := engine.Store.SaveResources(goalWrites(goal)); err != nil {
			t.Fatal(err)
		}
		content, err := engine.codexInput(t.Context(), record, input)
		if err != nil {
			t.Fatal(err)
		}
		if strings.Contains(JSON(content), goal.Objective) != (status == "active") ||
			content[len(content)-1]["text"] != input[0].Text {
			t.Fatalf("unexpected input with %s goal: %v", status, content)
		}
	}
}

func useCodexTestProvider(t *testing.T, engine *Engine, provider providers.Client) {
	t.Helper()
	base := codextest.Responses(t, provider)
	if err := engine.Store.Patch("provider", "main-provider", map[string]any{
		"baseUrl": base, "credential": "fixture",
	}); err != nil {
		t.Fatal(err)
	}
}

func TestCodexContinuesNativeGoalInSameSession(t *testing.T) {
	engine, _ := testEngine(t, providers.New())
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "codex-goal"))
	const (
		objective = "Solve the fixture in two stages and verify the result."
		prompt    = "Set a goal and work toward it: " + objective
		progress  = "The first stage is done."
		blocked   = "The second stage is blocked on the fixture dependency."
		final     = "Both stages are done and the result is verified."
	)
	// Codex sends the next inference request and the goal notification over
	// independent connections. Subscribe before reading so neither ordering
	// can lose the committed projection while the provider waits.
	awaitActiveGoal := func(ctx context.Context) error {
		ctx, cancel := context.WithTimeout(ctx, 2*time.Second)
		defer cancel()
		events, unsubscribe := engine.Subscribe()
		defer unsubscribe()
		for {
			goal, err := engine.CurrentGoal(chat.ID)
			if err != nil {
				return err
			}
			if goal != nil && goal.Status == "active" && !goal.CodexResumeRequested && goal.Objective == objective {
				return nil
			}
			select {
			case <-ctx.Done():
				return fmt.Errorf("missing active goal projection: %+v: %w", goal, ctx.Err())
			case _, ok := <-events:
				if !ok {
					return fmt.Errorf("event subscription closed before the goal became active")
				}
			}
		}
	}
	var requests atomic.Int32
	useCodexTestProvider(t, engine, providerFunction(func(ctx context.Context, _ providers.Request) (providers.Result, error) {
		step := requests.Add(1)
		switch step {
		case 1:
			return providers.Result{Calls: []providers.Call{
				{ID: "start-goal", Name: "create_goal", Arguments: map[string]any{"objective": objective}},
			}}, nil
		case 2:
			return providers.Result{Text: progress}, nil
		case 3:
			if err := awaitActiveGoal(ctx); err != nil {
				t.Error(err)
			}
			return providers.Result{Calls: []providers.Call{
				{ID: "block-goal", Name: "update_goal", Arguments: map[string]any{"status": "blocked"}},
			}}, nil
		case 4:
			return providers.Result{Text: blocked}, nil
		case 5:
			if err := awaitActiveGoal(ctx); err != nil {
				t.Error(err)
			}
			return providers.Result{Calls: []providers.Call{
				{ID: "inspect-resumed-goal", Name: "get_goal", Arguments: map[string]any{}},
			}}, nil
		case 6:
			return providers.Result{Calls: []providers.Call{
				{ID: "finish-goal", Name: "update_goal", Arguments: map[string]any{"status": "complete"}},
			}}, nil
		case 7:
			return providers.Result{Text: final}, nil
		default:
			t.Errorf("unexpected provider request %d after the goal should be complete", step)
			return providers.Result{}, fmt.Errorf("unexpected fixture request %d", step)
		}
	}))
	if err := engine.Prompt(chat.ID, prompt); err != nil {
		t.Fatal(err)
	}
	if record := waitForAgent(t, engine, chat.ID); record.Status != "idle" || requests.Load() != 4 {
		t.Fatalf("native continuation did not stop at the blocker: %+v, requests=%d", record, requests.Load())
	}
	goal, err := engine.CurrentGoal(chat.ID)
	if err != nil || goal == nil || goal.Status != "blocked" {
		t.Fatalf("missing blocked goal projection: %+v, %v", goal, err)
	}
	if err := engine.ResumeInputs(chat.ID); err != nil {
		t.Fatal(err)
	}
	if record := waitForAgent(t, engine, chat.ID); record.Status != "idle" || requests.Load() != 7 {
		t.Fatalf("native goal did not finish after resume: %+v, requests=%d", record, requests.Load())
	}
	completed, err := engine.CurrentGoal(chat.ID)
	if err != nil || completed == nil || completed.ID != goal.ID || completed.Status != "complete" || completed.Objective != objective {
		t.Fatalf("missing completed goal projection: %+v, %v", completed, err)
	}
	history, err := engine.Store.MessageHistory(t.Context(), chat.ID)
	if err != nil {
		t.Fatal(err)
	}
	var messages []string
	for _, entry := range history {
		if entry.Role == "user" || entry.Role == "assistant" {
			messages = append(messages, entry.Content)
		}
	}
	if strings.Join(messages, "\n") != strings.Join([]string{prompt, progress, blocked, final}, "\n") {
		t.Fatalf("unexpected transcript: %v", messages)
	}
}

func TestCodexContinuesExistingShortChat(t *testing.T) {
	if os.Getenv("ZENTRALE_CODEX_INTEGRATION") == "" {
		t.Skip("requires the pinned Codex binary and loopback HTTP")
	}
	const (
		oldPrompt           = "Earlier user instruction marker 83f2."
		oldReply            = "Earlier assistant reply marker dc52."
		newPrompt           = "Continue the earlier chat marker 7d31."
		question            = "Which fixture should we use?"
		answer              = "Alpha"
		modelID             = "~deepseek/deepseek-flash-latest"
		updatedInstructions = "New custom instructions for the resumed short chat."
	)
	var requests atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/v1/responses" {
			http.NotFound(w, r)
			return
		}
		var request struct {
			Input json.RawMessage
			Model string
			Tools json.RawMessage
		}
		if err := json.NewDecoder(r.Body).Decode(&request); err != nil {
			t.Error(err)
			http.Error(w, "bad fixture request", http.StatusBadRequest)
			return
		}
		if request.Model != modelID {
			t.Errorf("unexpected chat model %q", request.Model)
		}
		if !strings.Contains(string(request.Tools), `"web_search"`) || !strings.Contains(string(request.Tools), `"web_read"`) {
			t.Error("the custom endpoint did not receive the fallback web tools")
		}
		step := requests.Add(1)
		input := string(request.Input)
		const shareRule = "DomainShare combines all search terms with AND"
		if step == 1 && (!strings.Contains(string(request.Tools), `"share_search"`) ||
			!strings.Contains(string(request.Tools), shareRule)) {
			t.Error("the DomainShare tool did not explain how it combines search terms")
		}
		if step == 3 && !strings.Contains(input, shareRule) {
			t.Error("resuming the short chat did not explain how DomainShare combines search terms")
		}
		if !strings.Contains(input, "Use private file shares and curated references only when the user asks you to use them or the task clearly depends") {
			t.Errorf("short chat missed the file-share policy at step %d", step)
		}
		if !strings.Contains(input, "use the native create_goal tool early") ||
			!strings.Contains(input, "After context compaction, check the latest request and pick up the remaining work") {
			t.Errorf("short chat missed the instructions for seeing longer work through at step %d", step)
		}
		if step == 3 && !strings.Contains(input, updatedInstructions) {
			t.Error("resuming the short chat did not apply the current instructions")
		}
		oldUserIndex := strings.Index(input, oldPrompt)
		oldAssistantIndex := strings.Index(input, oldReply)
		newUserIndex := strings.Index(input, newPrompt)
		if oldUserIndex < 0 || oldAssistantIndex <= oldUserIndex || newUserIndex <= oldAssistantIndex ||
			strings.Count(input, newPrompt) != 1 || strings.Contains(input, "stale tool data") {
			t.Errorf("model saw an incorrect imported conversation at step %d", step)
		}
		item := map[string]any{
			"type": "message", "role": "assistant", "id": fmt.Sprintf("reply-%d", step),
			"content": []map[string]string{{"type": "output_text", "text": fmt.Sprintf("Codex answer %d.", step)}},
		}
		if step == 1 {
			item = map[string]any{
				"type": "function_call", "name": "request_user_input", "call_id": "input-call",
				"arguments": JSON(map[string]any{"questions": []any{map[string]any{
					"id": "choice", "header": "Fixture", "question": question,
					"options": []map[string]string{
						{"label": answer, "description": "Use the first fixture."},
						{"label": "Beta", "description": "Use the second fixture."},
					},
				}}}),
			}
		}
		if step == 2 && (!strings.Contains(input, answer) || !strings.Contains(input, "input-call")) {
			t.Error("Codex did not return the user answer to the provider")
		}
		response := map[string]any{"id": fmt.Sprintf("response-%d", step)}
		events := []map[string]any{
			{"type": "response.created", "response": response},
			{"type": "response.output_item.done", "item": item},
		}
		responseWithUsage := map[string]any{"id": response["id"], "usage": map[string]any{
			"input_tokens": 40, "output_tokens": 10, "total_tokens": 50,
			"input_tokens_details": map[string]int{"cached_tokens": 20},
		}}
		events = append(events, map[string]any{"type": "response.completed", "response": responseWithUsage})
		w.Header().Set("Content-Type", "text/event-stream")
		for _, event := range events {
			fmt.Fprintf(w, "data: %s\n\n", JSON(event))
		}
	}))
	defer server.Close()

	engine, _ := testEngine(t, providers.New())
	owner := addTestChatUser(t, engine, "codex-migration")
	chat := createTestShortChat(t, engine, owner)
	token := "domainshare-fixture-token"
	if _, err := engine.SaveFileShare(FileShareConfig{
		Name: "Fixture documents", Protocol: "domainshare", Endpoint: "https://files.example.org",
	}, &token); err != nil {
		t.Fatal(err)
	}
	if err := engine.Store.Patch("provider", "main-provider", map[string]any{
		"kind": "openrouter", "baseUrl": server.URL + "/v1", "credential": "fixture",
	}); err != nil {
		t.Fatal(err)
	}
	model := domain.LanguageModel{ID: modelID, ProviderID: "main-provider", Name: "DeepSeek Flash", ContextWindow: 128000, PricesKnown: true}
	if err := engine.Store.PublishModels(model.ProviderID, model, domain.LanguageModel{ID: "test", ProviderID: model.ProviderID, ContextWindow: 128000}); err != nil {
		t.Fatal(err)
	}
	main := domain.ModelChoice{ProviderID: model.ProviderID, ModelID: model.ID}
	reviewer := domain.ModelChoice{ProviderID: model.ProviderID, ModelID: "test"}
	if err := engine.SaveModelPresetPolicy(ModelPresetPolicy{
		Presets: []domain.ModelChoice{main, reviewer}, Defaults: domain.ModelDefaults{Main: main, Approver: reviewer},
	}); err != nil {
		t.Fatal(err)
	}
	orphan := domain.Message{ID: "existing-prompt", AgentID: chat.ID, Role: "user", Content: oldPrompt, CreatedAt: time.Now().UTC()}
	if err := engine.Store.Save("message", orphan.ID, chat.ID, orphan); err != nil {
		t.Fatal(err)
	}
	if err := engine.appendMessage(chat.ID, "assistant", oldReply, "", "", ""); err != nil {
		t.Fatal(err)
	}
	if err := engine.appendMessage(chat.ID, "tool", "stale tool data", "", "old-call", "exec"); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.SubmitInput(chat.ID, "new-codex-input", newPrompt, "steer"); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(20 * time.Second)
	for {
		questions, err := engine.listAll("question", &chat.ID)
		if err != nil {
			t.Fatal(err)
		}
		if len(questions) == 1 {
			if questions[0]["title"] != question || questions[0]["status"] != "open" {
				t.Fatalf("unexpected question: %+v", questions[0])
			}
			if err := engine.AnswerQuestion(questions[0]["id"].(string), answer, "answered", ""); err != nil {
				t.Fatal(err)
			}
			break
		}
		var status domain.Agent
		if err := engine.Store.Load("agent", chat.ID, &status); err != nil {
			t.Fatal(err)
		}
		if status.Status == "error" || time.Now().After(deadline) {
			t.Fatalf("Codex question did not arrive: %+v", status)
		}
		time.Sleep(25 * time.Millisecond)
	}
	if record := waitForAgent(t, engine, chat.ID); record.Status != "idle" {
		t.Fatal(record.Error)
	}
	first, err := engine.Store.CodexThread(chat.ID)
	if err != nil {
		t.Fatal(err)
	}
	if err := engine.SaveShortChatSystemPrompt(updatedInstructions); err != nil {
		t.Fatal(err)
	}
	if err := engine.Prompt(chat.ID, "Continue after the App Server restart."); err != nil {
		t.Fatal(err)
	}
	if record := waitForAgent(t, engine, chat.ID); record.Status != "idle" {
		t.Fatal(record.Error)
	}
	second, err := engine.Store.CodexThread(chat.ID)
	if err != nil || second != first || requests.Load() != 3 {
		t.Fatalf("unexpected continuation, %v %v with %d requests: %v", first, second, requests.Load(), err)
	}
	messages, err := engine.Store.MessageHistory(t.Context(), chat.ID)
	if err != nil || len(messages) != 7 || messages[0].ID != orphan.ID ||
		messages[len(messages)-1].Content != "Codex answer 3." {
		t.Fatalf("unexpected transcript: %v %v", messages, err)
	}
}

func TestCodexRestoresActiveGoalOnReplacementThread(t *testing.T) {
	engine, _ := testEngine(t, nil)
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "goal-replacement"))
	old := domain.Goal{
		ID: codexGoalPrefix("previous") + "1:old", AgentID: chat.ID, Objective: "Finish the fixture",
		Status: "active", Origin: "agent", CodexResumeRequested: true, SourceInputIDs: []string{"original"},
	}
	if err := engine.Store.SaveResources(goalWrites(old)); err != nil {
		t.Fatal(err)
	}
	var requests atomic.Int32
	useCodexTestProvider(t, engine, providerFunction(func(ctx context.Context, request providers.Request) (providers.Result, error) {
		switch requests.Add(1) {
		case 1:
			if !strings.Contains(JSON(request.Messages), "Continue the fixture") {
				t.Error("goal displaced the explicit user turn")
			}
			deadline := time.Now().Add(4 * time.Second)
			for {
				goal, err := engine.CurrentGoal(chat.ID)
				if err != nil || goal == nil || time.Now().After(deadline) {
					t.Errorf("missing migrated goal: %+v, %v", goal, err)
					break
				}
				if goal.ID != old.ID && goal.Objective == old.Objective && !goal.CodexResumeRequested {
					break
				}
				select {
				case <-ctx.Done():
					return providers.Result{}, ctx.Err()
				case <-time.After(10 * time.Millisecond):
				}
			}
			return providers.Result{Text: "Working."}, nil
		case 2:
			return responseCalls(providers.Call{ID: "finish", Name: "update_goal", Arguments: map[string]any{"status": "complete"}}), nil
		case 3:
			return providers.Result{Text: "Done."}, nil
		}
		return providers.Result{}, fmt.Errorf("extra turn after completing the restored goal")
	}))
	if err := engine.Prompt(chat.ID, "Continue the fixture"); err != nil {
		t.Fatal(err)
	}
	final := waitForAgent(t, engine, chat.ID)
	thread, err := engine.Store.CodexThread(chat.ID)
	if err != nil {
		t.Fatal(err)
	}
	goal, err := engine.CurrentGoal(chat.ID)
	if err != nil || final.Status != "idle" || requests.Load() != 3 || goal == nil || goal.Status != "complete" ||
		!strings.HasPrefix(goal.ID, codexGoalPrefix(thread.ThreadID)) || len(goal.SourceInputIDs) != 2 || goal.SourceInputIDs[0] != "original" {
		t.Fatalf("replacement goal=%+v requests=%d error=%v %s", goal, requests.Load(), err, final.Error)
	}
}
