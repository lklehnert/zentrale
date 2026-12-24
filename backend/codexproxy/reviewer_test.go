package codexproxy

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func TestCodexUsesConfiguredReviewerModel(t *testing.T) {
	if os.Getenv("ZENTRALE_CODEX_INTEGRATION") == "" {
		t.Skip("requires the pinned Codex binary and loopback HTTP")
	}
	for _, test := range []struct {
		name, main, reviewer, wantReviewer string
		device                             bool
	}{
		{"bundled model alias", "openai/gpt-6.2-sol", "openai/gpt-6-luna", "openai/gpt-6-luna", false},
		{"unbundled ChatGPT model", "gpt-6.3-astra", "codex-auto-review", "codex-auto-review", true},
		{"unbundled model with custom reviewer", "example/latest", "openai/gpt-6-luna", "openai/gpt-6-luna", false},
		{"same model", "example/latest", "", "example/latest", false},
	} {
		t.Run(test.name, func(t *testing.T) {
			testCodexReviewerModel(t, test.main, test.reviewer, test.wantReviewer, test.device)
		})
	}
}

func testCodexReviewerModel(t *testing.T, model, reviewer, wantReviewer string, device bool) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancel()
	var turns, reviews atomic.Int32
	var reviewing atomic.Bool
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var request struct {
			Model     string
			Reasoning struct{ Effort string }
		}
		if r.URL.Path != "/v1/responses" || json.NewDecoder(r.Body).Decode(&request) != nil {
			http.Error(w, "unexpected call", http.StatusBadRequest)
			return
		}
		id, output := "main", "Fixture turn completed."
		wantModel := model
		if reviewing.Load() {
			wantModel = wantReviewer
			reviews.Add(1)
			if request.Reasoning.Effort != "low" {
				t.Errorf("review used %q, want low", request.Reasoning.Effort)
			}
			id = "review"
			output = `{"risk_level":"low","user_authorization":"high","outcome":"allow","rationale":"This is a fixed fixture."}`
		} else {
			turns.Add(1)
			if device && request.Reasoning.Effort != "xhigh" {
				t.Errorf("Astra turn used effort %q, want xhigh", request.Reasoning.Effort)
			}
		}
		if request.Model != wantModel {
			t.Errorf("Codex selected model %q, want %q", request.Model, wantModel)
			http.Error(w, "unexpected model", http.StatusBadRequest)
			return
		}
		w.Header().Set("Content-Type", "text/event-stream")
		events := []map[string]any{
			{"type": "response.created", "response": map[string]string{"id": id}},
			{"type": "response.output_item.done", "item": map[string]any{
				"type": "message", "id": id + "-answer", "role": "assistant", "content": []map[string]string{
					{"type": "output_text", "text": output},
				},
			}},
			{"type": "response.completed", "response": map[string]any{
				"id": id, "usage": map[string]int{"input_tokens": 10, "output_tokens": 5, "total_tokens": 15},
			}},
		}
		for _, event := range events {
			data, _ := json.Marshal(event)
			fmt.Fprintf(w, "data: %s\n\n", data)
		}
	}))
	defer server.Close()

	directory := testChatHome(t)
	binary, err := exec.LookPath("codex")
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("ZENTRALE_CODEX_BINARY", binary)
	guest := t.TempDir()
	relay := startFixtureExecutor(t, ctx, binary, guest)
	rules := filepath.Join(directory, "rules")
	if err := os.Mkdir(rules, 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(rules, "default.rules"), []byte(
		`prefix_rule(pattern=["printf", "codex-approval-fixture"], decision="prompt")`+"\n",
	), 0600); err != nil {
		t.Fatal(err)
	}
	provider := domain.Provider{Kind: "openrouter", BaseURL: server.URL + "/v1"}
	if device {
		provider.Kind, provider.AuthMode = "openai", "device"
		provider.OAuth = &domain.OAuthTokens{AccessToken: "fixture-access-token", AccountID: "fixture-account"}
	}
	client, err := StartSession(ctx, Session{
		Directory: directory, Provider: provider,
		Model: domain.LanguageModel{ID: model}, ReviewerModelID: reviewer, ReviewerEffort: "low", CacheKey: "test", Relay: relay,
	})
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()

	var thread struct{ Thread struct{ ID string } }
	if err := client.Call(ctx, "thread/start", map[string]any{
		"cwd": guest, "sandbox": "read-only",
		"environments": []map[string]string{{"environmentId": "vm", "cwd": guest}},
	}, &thread); err != nil {
		t.Fatal(err)
	}
	if err := client.Turn(ctx, thread.Thread.ID, map[string]any{
		"input":  []map[string]string{{"type": "text", "text": "Run the turn fixture."}},
		"effort": "xhigh",
	}, func(context.Context, Message) error { return nil }); err != nil {
		t.Fatal(err)
	}
	if turns.Load() != 1 {
		t.Fatalf("expected one request to the selected chat model, got %d", turns.Load())
	}
	var result struct {
		CallID     string
		Assessment *struct{ Outcome string }
	}
	// This RPC performs the review only. The injected command never runs.
	reviewing.Store(true)
	if err := client.Call(ctx, "thread/guardianReview", map[string]any{
		"threadId": thread.Thread.ID,
		"toolCall": map[string]string{
			"type": "function_call", "name": "exec_command", "call_id": "approval-fixture",
			"arguments": `{"cmd":"printf codex-approval-fixture","login":false,"sandbox_permissions":"require_escalated","justification":"Run the fixed review fixture."}`,
		},
	}, &result); err != nil {
		t.Fatal(err)
	}
	if result.CallID != "approval-fixture" || result.Assessment == nil || result.Assessment.Outcome != "allow" || reviews.Load() != 1 {
		t.Fatalf("unexpected assessment %v from %d reviewer calls", result.Assessment, reviews.Load())
	}
}
