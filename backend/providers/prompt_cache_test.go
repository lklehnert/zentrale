package providers

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestPromptCacheHintsAndReportedUsage(t *testing.T) {
	for _, test := range []struct {
		kind, model, endpoint string
		want                  map[string]string
	}{
		{"anthropic", "claude-sonnet-4-6", "/messages", map[string]string{"cache_control": `{"type":"ephemeral"}`}},
		{"mistral", "mistral-large-latest", "/chat/completions", map[string]string{"prompt_cache_key": `"thread"`}},
		{"openrouter", "~anthropic/claude-sonnet-latest", "/chat/completions", map[string]string{"session_id": `"thread"`, "cache_control": `{"type":"ephemeral"}`}},
		{"openrouter", "google/gemini-3-flash", "/chat/completions", map[string]string{"session_id": `"thread"`}},
		{"commandcode", "claude-sonnet-5-5", "/messages", map[string]string{"cache_control": `{"type":"ephemeral"}`}},
		{"commandcode", "deepseek/example", "/chat/completions", nil},
	} {
		t.Run(test.kind+"/"+test.model, func(t *testing.T) {
			type bodyWithHeaders struct {
				body   map[string]any
				header http.Header
			}
			requests := make(chan bodyWithHeaders, 2)
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				if r.URL.Path != test.endpoint {
					t.Errorf("wrong endpoint: %s", r.URL.Path)
				}
				var body map[string]any
				if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
					t.Error(err)
				}
				requests <- bodyWithHeaders{body, r.Header}
				if test.endpoint == "/messages" {
					w.Header().Set("Content-Type", "text/event-stream")
					for _, event := range []string{
						`{"type":"message_start","message":{"usage":{"input_tokens":9,"cache_read_input_tokens":80,"cache_creation_input_tokens":11,"cache_creation":{"ephemeral_1h_input_tokens":4}}}}`,
						`{"type":"content_block_start","index":0,"content_block":{"type":"text","text":"done"}}`,
						`{"type":"content_block_stop","index":0}`,
						`{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}`,
						`{"type":"message_stop"}`,
					} {
						_, _ = fmt.Fprintf(w, "data: %s\n\n", event)
					}
					return
				}
				_, _ = w.Write([]byte(`{"choices":[{"message":{"content":"done"}}],"usage":{"prompt_tokens":100,"completion_tokens":3,"prompt_tokens_details":{"cached_tokens":80,"cache_write_tokens":11,"cache_write_tokens_details":{"ttl_12h_tokens":4}}}}`))
			}))
			defer server.Close()

			client := New()
			request := Request{
				Config: domain.Provider{Kind: test.kind, BaseURL: server.URL, Credential: "key"},
				Model:  domain.LanguageModel{ID: test.model, InferenceEndpoint: test.endpoint},
				System: "stable", Messages: []domain.Message{{Role: "user", Content: "continue"}}, CacheKey: "thread",
			}
			for _, mode := range []string{"auto", "off"} {
				request.Config.PromptCacheMode = mode
				result, err := client.Complete(t.Context(), request)
				if err != nil || result.Text != "done" || !result.UsageKnown || !result.CacheReadKnown || !result.CacheWriteKnown ||
					result.InputTokens != 100 || result.CachedTokens != 80 || result.CacheWriteTokens != 11 || result.CacheWriteLongTokens != 4 {
					t.Fatalf("inference or cache usage missing: %+v, %v", result, err)
				}
				captured := <-requests
				if test.kind == "commandcode" && captured.header.Get("Authorization") != "Bearer key" {
					t.Fatal("Command Code API key was not sent")
				}
				for _, field := range []string{"cache_control", "prompt_cache_key", "session_id"} {
					want := test.want[field]
					if mode == "off" || want == "" {
						want = "null"
					}
					if encodeWire(captured.body[field]) != want {
						t.Fatalf("%s mode sent %s=%v, want %s", mode, field, captured.body[field], want)
					}
				}
			}
		})
	}
}

func TestPromptCacheFallbackKeepsOtherHintsAndRemembersRejection(t *testing.T) {
	requests := make(chan map[string]any, 4)
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var body map[string]any
		_ = json.NewDecoder(r.Body).Decode(&body)
		requests <- body
		if body["cache_control"] != nil {
			w.WriteHeader(http.StatusBadRequest)
			_, _ = w.Write([]byte(`{"error":{"code":"unsupported_parameter","param":"cache_control"}}`))
			return
		}
		_, _ = w.Write([]byte(`{"choices":[{"message":{"content":"done"}}]}`))
	}))
	defer server.Close()

	client := New()
	request := Request{Config: domain.Provider{Kind: "openrouter", BaseURL: server.URL}, Model: domain.LanguageModel{ID: "anthropic/test"}, CacheKey: "thread"}
	for range 2 {
		if _, err := client.Complete(t.Context(), request); err != nil {
			t.Fatal(err)
		}
	}
	if len(requests) != 3 {
		t.Fatalf("expected rejection, fallback and next turn, got %d requests", len(requests))
	}
	for i := range 3 {
		body := <-requests
		if body["session_id"] != "thread" || (body["cache_control"] != nil) != (i == 0) {
			t.Fatal("unexpected cache hints", body)
		}
	}
}
