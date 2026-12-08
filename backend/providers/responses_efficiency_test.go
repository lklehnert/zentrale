package providers

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/lklehnert/zentrale/domain"
)

func socketFixtureRequest(address string) Request {
	return Request{Config: domain.Provider{ID: "test", Kind: "openai", AuthMode: "api", BaseURL: address, ResponsesTransport: "websocket", PromptCacheMode: "off"}, Model: domain.LanguageModel{ID: "test"}, System: "Keep the task", CacheKey: "thread", Messages: []domain.Message{{Role: "user", Content: strings.Repeat("original task; ", 500)}}}
}

func fixtureCompleted(id string) map[string]any {
	return map[string]any{"type": "response.completed", "response": map[string]any{"id": id, "status": "completed", "output": []any{map[string]any{"type": "message", "role": "assistant", "content": []any{map[string]any{"type": "output_text", "text": "done"}}}}, "usage": map[string]any{"input_tokens": 100, "output_tokens": 5, "input_tokens_details": map[string]any{"cached_tokens": 80}}}}
}

func TestResponsesSocketUsesHTTP1WithSharedHTTP2Transport(t *testing.T) {
	var upgrades atomic.Int32
	server := httptest.NewUnstartedServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodPost {
			if r.ProtoMajor != 2 {
				t.Errorf("HTTP request negotiated %s", r.Proto)
			}
			_ = json.NewEncoder(w).Encode(fixtureCompleted("http")["response"])
			return
		}
		if r.ProtoMajor != 1 || r.TLS.NegotiatedProtocol != "http/1.1" {
			t.Errorf("WebSocket request negotiated %s over %q", r.Proto, r.TLS.NegotiatedProtocol)
		}
		connection, err := (&websocket.Upgrader{}).Upgrade(w, r, nil)
		if err != nil {
			t.Error(err)
			return
		}
		defer connection.Close()
		var body map[string]any
		if err := connection.ReadJSON(&body); err != nil {
			t.Error(err)
			return
		}
		upgrades.Add(1)
		_ = connection.WriteJSON(fixtureCompleted("socket"))
	}))
	server.EnableHTTP2 = true
	server.TLS = &tls.Config{NextProtos: []string{"h2", "http/1.1"}}
	server.StartTLS()
	defer server.Close()

	client := New()
	client.HTTP = server.Client()
	request := socketFixtureRequest(server.URL)
	for _, transport := range []string{"http", "websocket", "http"} {
		request.Config.ResponsesTransport = transport
		if result, err := client.Complete(t.Context(), request); err != nil || result.Text != "done" {
			t.Fatalf("%s request: %+v, %v", transport, result, err)
		}
	}
	if upgrades.Load() != 1 {
		t.Fatal("WebSocket silently fell back to HTTP")
	}
}

func TestResponsesAttemptObserverIncludesFailedHTTPAttemptsWithoutInventedUsage(t *testing.T) {
	var calls atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if calls.Add(1) == 1 {
			w.WriteHeader(500)
			return
		}
		_ = json.NewEncoder(w).Encode(fixtureCompleted("retry")["response"])
	}))
	defer server.Close()
	client := New()
	client.waitRetry = func(context.Context, time.Duration) error { return nil }
	request := socketFixtureRequest(server.URL)
	request.Config.ResponsesTransport = "http"
	attempts := []domain.InferenceAttempt{}
	ctx := WithAttemptObserver(context.Background(), func(attempt domain.InferenceAttempt) { attempts = append(attempts, attempt) })
	if _, err := client.Complete(ctx, request); err != nil {
		t.Fatal(err)
	}
	if len(attempts) != 2 || attempts[0].Status != 500 || attempts[0].TokensKnown || attempts[1].Status != 200 || !attempts[1].TokensKnown || attempts[0].SentBytes <= 0 {
		t.Fatal(attempts)
	}
}

func TestResponsesSocketUnsupportedHandshakeFallsBackAndIsRemembered(t *testing.T) {
	var sockets, posts atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == "GET" {
			sockets.Add(1)
			http.NotFound(w, r)
			return
		}
		posts.Add(1)
		_ = json.NewEncoder(w).Encode(fixtureCompleted("http")["response"])
	}))
	defer server.Close()
	client := New()
	request := socketFixtureRequest(server.URL)
	for range 2 {
		if _, err := client.Complete(context.Background(), request); err != nil {
			t.Fatal(err)
		}
	}
	if sockets.Load() != 1 || posts.Load() != 2 {
		t.Fatal("unsupported transport was repeatedly probed", sockets.Load(), posts.Load())
	}
}

func TestResponsesSocketPolicyRejectionDoesNotFallBackToHTTP(t *testing.T) {
	var sockets, posts atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodPost {
			posts.Add(1)
			_ = json.NewEncoder(w).Encode(fixtureCompleted("http")["response"])
			return
		}
		sockets.Add(1)
		w.WriteHeader(http.StatusForbidden)
		_, _ = w.Write([]byte(`{"error":{"code":"cyber_policy"}}`))
	}))
	defer server.Close()
	client := New()

	_, err := client.Complete(context.Background(), socketFixtureRequest(server.URL))
	if !IsCyberPolicyError(err) || sockets.Load() != 1 || posts.Load() != 0 {
		t.Fatal(err, sockets.Load(), posts.Load())
	}
}

func TestResponsesSocketCancellationStopsRead(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		connection, err := (&websocket.Upgrader{}).Upgrade(w, r, nil)
		if err != nil {
			return
		}
		defer connection.Close()
		for {
			if _, _, err := connection.ReadMessage(); err != nil {
				return
			}
		}
	}))
	defer server.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	started := time.Now()
	_, err := New().Complete(ctx, socketFixtureRequest(server.URL))
	if err == nil || time.Since(started) > time.Second {
		t.Fatal("cancellation did not close socket", err)
	}
}

func TestResponsesCacheBoundariesAreStableAndUnsupportedParametersFallBack(t *testing.T) {
	for _, reject := range []bool{false, true} {
		t.Run(fmt.Sprint(reject), func(t *testing.T) {
			var count atomic.Int32
			var first []any
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				var body map[string]any
				_ = json.NewDecoder(r.Body).Decode(&body)
				number := count.Add(1)
				if reject && number == 1 {
					w.WriteHeader(400)
					_, _ = w.Write([]byte(`{"error":{"code":"unsupported_parameter","param":"input[0].content[0].prompt_cache_breakpoint"}}`))
					return
				}
				if reject {
					if body["prompt_cache_options"] != nil {
						t.Error("rejected cache option repeated")
					}
				} else {
					if asObject(body["prompt_cache_options"])["mode"] != "implicit" {
						t.Error("implicit tail caching was disabled")
					}
					input := asArray(body["input"])
					if number == 1 {
						first = input
					} else if encodeWire(first) != encodeWire(input[:len(first)]) {
						t.Error("appending messages changed old breakpoints")
					}
				}
				_ = json.NewEncoder(w).Encode(fixtureCompleted("cache")["response"])
			}))
			defer server.Close()
			client := New()
			request := socketFixtureRequest(server.URL)
			request.Config.ResponsesTransport = "http"
			request.Config.PromptCacheMode = "explicit"
			request.Messages = append(request.Messages, domain.Message{Role: "context", Content: "Stable runtime baseline"})
			original := encodeWire(request.Messages)
			if _, err := client.Complete(context.Background(), request); err != nil {
				t.Fatal(err)
			}
			if encodeWire(request.Messages) != original {
				t.Fatal("cache annotations changed stored messages")
			}
			request.Messages = append(request.Messages, domain.Message{Role: "user", Content: "new input"})
			if _, err := client.Complete(context.Background(), request); err != nil {
				t.Fatal(err)
			}
			expected := int32(2)
			if reject {
				expected = 3
			}
			if count.Load() != expected {
				t.Fatal(count.Load())
			}
		})
	}
}

func TestResponsesBreakpointsPreserveUnmarkedBody(t *testing.T) {
	body := map[string]any{"input": []any{
		map[string]any{"role": "user", "content": "original user message"},
		map[string]any{"role": "developer", "content": []any{map[string]any{"type": "input_text", "text": "instructions"}}},
		map[string]any{"type": "function_call_output", "call_id": "latest", "output": "saved output"},
	}}
	original := encodeWire(body)
	decorated := withResponsesBreakpoints(body)
	if encodeWire(body) != original || strings.Count(encodeWire(decorated), `"prompt_cache_breakpoint"`) != 2 {
		t.Fatal("breakpoint decoration changed the fallback body or missed the cache boundaries")
	}
	if asArray(decorated["input"])[2].(map[string]any)["output"] != "saved output" {
		t.Fatal("decoration modified a tool result")
	}
}

func BenchmarkResponsesCacheBreakpoints(b *testing.B) {
	request := socketFixtureRequest("http://localhost")
	for index := range 24 {
		request.Messages = append(request.Messages, domain.Message{Role: "tool", CallID: fmt.Sprint(index), Content: strings.Repeat("tool output\n", 1024)})
	}
	body := map[string]any{"input": textMessages(request.Messages)}
	b.Run("with_serialized_fallback", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			if _, err := json.Marshal(body); err != nil {
				b.Fatal(err)
			}
			_ = withResponsesBreakpoints(body)
		}
	})
	b.Run("copy_on_write", func(b *testing.B) {
		b.ReportAllocs()
		for b.Loop() {
			_ = withResponsesBreakpoints(body)
		}
	})
}

func TestResponsesCacheAutoIsLimitedToKnownPublicRoutes(t *testing.T) {
	client := New()
	request := socketFixtureRequest("https://api.openai.com/v1")
	request.Model.ID = "gpt-6.1-sol"
	request.Config.PromptCacheMode = "auto"
	if !client.useResponsesBreakpoints(request) {
		t.Fatal("public supported model lost cache annotations")
	}
	request.Config.AuthMode = "device"
	request.Config.BaseURL = "https://chatgpt.com/backend-api/codex"
	if client.useResponsesBreakpoints(request) {
		t.Fatal("private account capabilities were assumed")
	}
	request.Config.PromptCacheMode = "explicit"
	if !client.useResponsesBreakpoints(request) {
		t.Fatal("account opt-in ignored")
	}
	request.Config.PromptCacheMode = "off"
	if client.useResponsesBreakpoints(request) {
		t.Fatal("cache opt-out ignored")
	}
}
