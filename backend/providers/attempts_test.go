package providers

import (
	"context"
	"encoding/json"
	"net/http"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func TestAttemptUsageKeepsProviderTokenSemantics(t *testing.T) {
	for _, test := range []struct {
		name                  string
		protocol              inferenceProtocol
		body                  map[string]any
		input, output, cached int
	}{
		{"anthropic", protocolMessages, map[string]any{"usage": map[string]any{"input_tokens": 10, "output_tokens": 2, "cache_read_input_tokens": 20, "cache_creation_input_tokens": 5}}, 35, 2, 20},
		{"chat", protocolChatCompletions, map[string]any{"usage": map[string]any{"prompt_tokens": 30, "completion_tokens": 4, "prompt_tokens_details": map[string]any{"cached_tokens": 10}}}, 30, 4, 10},
		{"gemini", protocolGenerateContent, map[string]any{"usageMetadata": map[string]any{"promptTokenCount": 40, "candidatesTokenCount": 5, "thoughtsTokenCount": 6, "cachedContentTokenCount": 12}}, 40, 11, 12},
	} {
		t.Run(test.name, func(t *testing.T) {
			var attempt domain.InferenceAttempt
			ctx := WithAttemptObserver(context.Background(), func(value domain.InferenceAttempt) { attempt = value })
			var body map[string]any
			if err := json.Unmarshal([]byte(encodeWire(test.body)), &body); err != nil {
				t.Fatal(err)
			}
			observeAttempt(ctx, test.protocol, time.Now(), 100, 200, body, nil)
			if !attempt.TokensKnown || !attempt.CacheReadKnown || attempt.InputTokens != test.input || attempt.OutputTokens != test.output || attempt.CachedTokens != test.cached {
				t.Fatal(attempt)
			}
		})
	}
}

func TestAuxiliaryInferenceDoesNotRepeatOrRedirect(t *testing.T) {
	for _, status := range []int{http.StatusServiceUnavailable, http.StatusTemporaryRedirect} {
		calls := 0
		client := New()
		client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
			calls++
			_ = request.Body.Close()
			response := fixtureResponse(status, "{}")
			response.Header.Set("Location", "https://provider.example/retry")
			return response, nil
		})
		var attempts []domain.InferenceAttempt
		ctx := WithAttemptObserver(t.Context(), func(attempt domain.InferenceAttempt) { attempts = append(attempts, attempt) })
		request := Request{Config: domain.Provider{Kind: "openai", BaseURL: "https://provider.example"}, Model: domain.LanguageModel{ID: "test"}}
		if _, err := client.Complete(ctx, request); err == nil || calls != 1 {
			t.Fatalf("HTTP %d: calls=%d, error=%v", status, calls, err)
		}
		if len(attempts) != 1 || attempts[0].Status != status || attempts[0].TokensKnown || attempts[0].SentBytes <= 0 {
			t.Fatal(attempts)
		}
	}
}
