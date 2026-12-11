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
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancel()
	const reviewer = "openai/gpt-6-luna"
	var reviews atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var request struct{ Model string }
		if r.URL.Path != "/v1/responses" || json.NewDecoder(r.Body).Decode(&request) != nil {
			http.Error(w, "unexpected call", http.StatusBadRequest)
			return
		}
		if request.Model != reviewer {
			t.Errorf("Codex selected reviewer %q, want %q", request.Model, reviewer)
			http.Error(w, "unexpected reviewer", http.StatusBadRequest)
			return
		}
		reviews.Add(1)
		w.Header().Set("Content-Type", "text/event-stream")
		events := []map[string]any{
			{"type": "response.created", "response": map[string]string{"id": "review"}},
			{"type": "response.output_item.done", "item": map[string]any{
				"type": "message", "id": "assessment", "role": "assistant", "content": []map[string]string{
					{"type": "output_text", "text": `{"risk_level":"low","user_authorization":"high","outcome":"allow","rationale":"This is a fixed fixture."}`},
				},
			}},
			{"type": "response.completed", "response": map[string]any{
				"id": "review", "usage": map[string]int{"input_tokens": 10, "output_tokens": 5, "total_tokens": 15},
			}},
		}
		for _, event := range events {
			data, _ := json.Marshal(event)
			fmt.Fprintf(w, "data: %s\n\n", data)
		}
	}))
	defer server.Close()

	directory := t.TempDir()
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
	client, err := StartSession(ctx, Session{
		Directory: directory, Provider: domain.Provider{Kind: "openrouter", BaseURL: server.URL + "/v1"},
		Model: domain.LanguageModel{ID: "openai/gpt-6.2-sol"}, ReviewerModelID: reviewer, CacheKey: "test", Relay: relay,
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
	var result struct {
		CallID     string
		Assessment *struct{ Outcome string }
	}
	// This RPC performs the review only. The injected command never runs.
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
