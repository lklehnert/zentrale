package agent

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/codextest"
	"github.com/lklehnert/zentrale/providers"
)

func useCodexTestProvider(t *testing.T, engine *Engine, provider providers.Client) {
	t.Helper()
	base := codextest.Responses(t, provider)
	if err := engine.Store.Patch("provider", "main-provider", map[string]any{
		"baseUrl": base, "credential": "fixture",
	}); err != nil {
		t.Fatal(err)
	}
}

func TestCodexContinuesExistingShortChat(t *testing.T) {
	if os.Getenv("ZENTRALE_CODEX_INTEGRATION") == "" {
		t.Skip("requires the pinned Codex binary and loopback HTTP")
	}
	const (
		oldPrompt = "Earlier user instruction marker 83f2."
		oldReply  = "Earlier assistant reply marker dc52."
		newPrompt = "Continue the earlier chat marker 7d31."
		question  = "Which fixture should we use?"
		answer    = "Alpha"
		modelID   = "~deepseek/deepseek-flash-latest"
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
	if err := engine.Store.Patch("provider", "main-provider", map[string]any{
		"kind": "openrouter", "baseUrl": server.URL + "/v1", "credential": "fixture",
	}); err != nil {
		t.Fatal(err)
	}
	model := domain.LanguageModel{ID: modelID, ProviderID: "main-provider", Name: "DeepSeek Flash", ContextWindow: 128000, PricesKnown: true}
	if err := engine.Store.Save("model", modelResourceID(model.ProviderID, model.ID), model.ProviderID, model); err != nil {
		t.Fatal(err)
	}
	main := domain.ModelChoice{ProviderID: model.ProviderID, ModelID: model.ID}
	reviewer := domain.ModelChoice{ProviderID: model.ProviderID, ModelID: "test"}
	if err := engine.SaveModelPresetPolicy(ChatModels, ModelPresetPolicy{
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
