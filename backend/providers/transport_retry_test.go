package providers

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func TestProviderRecoversFromTruncatedStreamsAcrossProtocols(t *testing.T) {
	for _, fixture := range streamingFixtures() {
		t.Run(fixture.kind, func(t *testing.T) {
			var attempts atomic.Int32
			var mutex sync.Mutex
			var payload string
			server := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
				body, _ := io.ReadAll(request.Body)
				attempt := attempts.Add(1)
				mutex.Lock()
				if attempt == 1 {
					payload = string(body)
				} else if string(body) != payload {
					t.Error("retry changed context, tools or cache identity")
				}
				mutex.Unlock()
				writer.Header().Set("Content-Type", "text/event-stream")
				fmt.Fprint(writer, fixture.prefix)
				if attempt > 1 {
					fmt.Fprint(writer, fixture.suffix)
				}
			}))
			defer server.Close()
			client := New()
			client.waitRetry = func(context.Context, time.Duration) error { return nil }
			result, err := client.Complete(context.Background(), Request{
				Config: domain.Provider{Kind: fixture.kind, BaseURL: server.URL},
				Model:  domain.LanguageModel{ID: "test"}, CacheKey: "stable-cache-key",
			})
			if err != nil || result.Text != "Hello" || !result.UnexpectedToolCall || attempts.Load() != 2 {
				t.Fatal(result, err, attempts.Load())
			}
		})
	}
}

func TestHTTPClientTimeoutWhileReadingBodyGetsAFreshAttempt(t *testing.T) {
	for _, headersOnly := range []bool{false, true} {
		t.Run(fmt.Sprint(headersOnly), func(t *testing.T) {
			var attempts atomic.Int32
			server := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
				_, _ = io.Copy(io.Discard, request.Body)
				if attempts.Add(1) == 1 {
					if !headersOnly {
						writer.Header().Set("Content-Type", "application/json")
						fmt.Fprint(writer, `{"ok":`)
						writer.(http.Flusher).Flush()
					}
					<-request.Context().Done()
					return
				}
				fmt.Fprint(writer, `{"ok":true}`)
			}))
			defer server.Close()
			client := New()
			// Reproduce the old production limit in milliseconds, including the
			// exact "Client.Timeout ... while reading body" error path.
			client.HTTP.Timeout = 50 * time.Millisecond
			client.waitRetry = func(context.Context, time.Duration) error { return nil }
			result, err := client.post(context.Background(), domain.Provider{BaseURL: server.URL}, "/inference", map[string]any{}, streamRequest{})
			if err != nil || result["ok"] != true || attempts.Load() != 2 {
				t.Fatal(result, err, attempts.Load())
			}
		})
	}
}

func TestHealthyStreamCanOutliveTheIdleBudget(t *testing.T) {
	client := New()
	if client.HTTP.Timeout != 0 {
		t.Fatal("a fixed HTTP deadline still interrupts healthy generations")
	}
	client.idleTimeout = 150 * time.Millisecond
	var attempts atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		attempts.Add(1)
		writer.Header().Set("Content-Type", "text/event-stream")
		for range 12 {
			fmt.Fprint(writer, ": keepalive\n\n")
			writer.(http.Flusher).Flush()
			select {
			case <-request.Context().Done():
				return
			case <-time.After(20 * time.Millisecond):
			}
		}
		fmt.Fprint(writer, "data: {\"type\":\"response.completed\",\"response\":{\"output\":[]}}\n\n")
	}))
	defer server.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	_, err := client.Complete(ctx, Request{Config: domain.Provider{Kind: "openai", BaseURL: server.URL}, Model: domain.LanguageModel{ID: "test"}})
	if err != nil || attempts.Load() != 1 {
		t.Fatal(err, attempts.Load())
	}
}

func TestIdleStreamIsClosedAndRetriedWithAFreshContext(t *testing.T) {
	var attempts atomic.Int32
	stopped := make(chan struct{})
	server := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		_, _ = io.Copy(io.Discard, request.Body)
		if attempts.Add(1) == 1 {
			writer.Header().Set("Content-Type", "text/event-stream")
			fmt.Fprint(writer, ": keepalive\n\n")
			writer.(http.Flusher).Flush()
			<-request.Context().Done()
			close(stopped)
			return
		}
		fmt.Fprint(writer, `{"ok":true}`)
	}))
	defer server.Close()
	client := New()
	client.idleTimeout = 50 * time.Millisecond
	client.waitRetry = func(context.Context, time.Duration) error { return nil }
	result, err := client.post(context.Background(), domain.Provider{BaseURL: server.URL}, "/inference", map[string]any{}, streamRequest{})
	if err != nil || result["ok"] != true || attempts.Load() != 2 {
		t.Fatal(result, err, attempts.Load())
	}
	select {
	case <-stopped:
	case <-time.After(time.Second):
		t.Fatal("the stalled request was left running")
	}
}

func TestTransportDisconnectsHaveBoundedRetries(t *testing.T) {
	client, attempts := New(), 0
	client.waitRetry = func(context.Context, time.Duration) error { return nil }
	client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
		attempts++
		request.Body.Close()
		return nil, io.ErrUnexpectedEOF
	})
	_, err := client.post(context.Background(), domain.Provider{BaseURL: "https://provider.example"}, "/inference", map[string]any{}, streamRequest{})
	if !errors.Is(err, io.ErrUnexpectedEOF) || attempts != providerAttempts {
		t.Fatal(err, attempts)
	}
}

func TestCallerDeadlineNeverStartsAnotherModelRequest(t *testing.T) {
	client, attempts := New(), 0
	client.waitRetry = func(context.Context, time.Duration) error {
		t.Fatal("a cancelled caller must not back off or retry")
		return nil
	}
	client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
		attempts++
		request.Body.Close()
		<-request.Context().Done()
		return nil, request.Context().Err()
	})
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Millisecond)
	defer cancel()
	_, err := client.post(ctx, domain.Provider{BaseURL: "https://provider.example"}, "/inference", map[string]any{}, streamRequest{})
	if !errors.Is(err, context.DeadlineExceeded) || attempts != 1 {
		t.Fatal(err, attempts)
	}
}

func TestProviderRetriesOnlyRecoverableResponseFailures(t *testing.T) {
	for _, fixture := range []struct {
		name     string
		protocol inferenceProtocol
		body     string
		retry    bool
	}{
		{"truncated JSON", protocolResponses, `{"output":[`, true},
		{"empty body", protocolResponses, "", true},
		{"truncated SSE event", protocolResponses, "data: {\"type\":\"response.completed\",\"response\":", true},
		{"failed JSON", protocolResponses, `{"status":"failed","error":{"code":"server_error"}}`, true},
		{"failed SSE", protocolResponses, "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"server_error\"}}}\n\n", true},
		{"overloaded Responses JSON", protocolResponses, `{"status":"failed","error":{"code":"server_is_overloaded"}}`, true},
		{"overloaded Responses SSE", protocolResponses, "data: " + `{"type":"error","error":{"code":"server_is_overloaded","message":"Our servers are currently overloaded. Please try again later."}}` + "\n\n", true},
		{"gateway timeout in SSE", protocolResponses, "data: " + `{"type":"error","status":504,"error":{"message":"Gateway timeout"}}` + "\n\n", true},
		{"quota error with timeout status", protocolResponses, `{"status":504,"error":{"code":"insufficient_quota"}}`, false},
		{"context limit with timeout status", protocolResponses, `{"status":408,"error":{"code":"context_length_exceeded"}}`, false},
		{"policy error with timeout status", protocolResponses, `{"status":504,"error":{"code":"cyber_policy"}}`, false},
		{"Anthropic overloaded", protocolMessages, "event: error\ndata: {\"error\":{\"type\":\"overloaded_error\"}}\n\n", true},
		{"billing in JSON", protocolResponses, `{"error":{"code":"insufficient_quota"}}`, false},
		{"Anthropic billing", protocolMessages, "event: error\ndata: {\"error\":{\"type\":\"credit_balance_too_low\"}}\n\n", false},
		{"chat token limit", protocolChatCompletions, "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n", false},
		{"Gemini token limit", protocolGenerateContent, "data: {\"candidates\":[{\"index\":0,\"finishReason\":\"MAX_TOKENS\"}]}\n\n", false},
		{"malformed framed SSE", protocolResponses, "data: {invalid}\n\n", false},
	} {
		t.Run(fixture.name, func(t *testing.T) {
			client, attempts, retries := New(), 0, 0
			client.waitRetry = func(context.Context, time.Duration) error { retries++; return nil }
			client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
				attempts++
				request.Body.Close()
				if attempts == 1 {
					return fixtureResponse(200, fixture.body), nil
				}
				return fixtureResponse(200, `{"ok":true}`), nil
			})
			result, err := client.post(context.Background(), domain.Provider{BaseURL: "https://provider.example"}, "/inference", map[string]any{}, streamRequest{protocol: fixture.protocol})
			if fixture.retry {
				if err != nil || result["ok"] != true || attempts != 2 || retries != 1 {
					t.Fatal(result, err, attempts, retries)
				}
			} else if err == nil || result != nil || attempts != 1 || retries != 0 {
				t.Fatal("permanent error was retried or exposed an unfinished response", result, err, attempts, retries)
			}
		})
	}
}

type streamingFixture struct {
	kind, path, prefix, suffix string
}

func streamingFixtures() []streamingFixture {
	return []streamingFixture{
		{
			"mistral",
			"/chat/completions",

			"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":[{\"type\":\"thinking\",\"thinking\":[{\"type\":\"text\",\"text\":\"private \"}]}]}}]}\n\n" +
				"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":[{\"type\":\"thinking\",\"thinking\":[{\"type\":\"text\",\"text\":\"continuation\"}]},{\"type\":\"text\",\"text\":\"Hel\"}]}}]}\n\n",

			"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\",\"tool_calls\":[{\"index\":0,\"id\":\"call\",\"function\":{\"name\":\"harness\",\"arguments\":\"{\\\"action\\\":\\\"note_list\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":20,\"prompt_tokens_details\":{\"cached_tokens\":60}}}\n\ndata: [DONE]\n\n",
		},
		{
			"openai",
			"/responses",

			"data: {\"type\":\"response.reasoning_text.delta\",\"delta\":\"private\"}\n\n" +
				"data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hel\"}\n\n",

			"data: {\"type\":\"response.output_text.delta\",\"delta\":\"lo\"}\n\n" +
				"data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"reasoning\",\"encrypted_content\":\"signature\"},{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"Hello\"}]},{\"type\":\"function_call\",\"call_id\":\"call\",\"name\":\"harness\",\"arguments\":\"{\\\"action\\\":\\\"note_list\\\"}\"}],\"usage\":{\"input_tokens\":100,\"output_tokens\":20,\"input_tokens_details\":{\"cached_tokens\":60}}}}\n\n",
		},
		{
			"openrouter",
			"/chat/completions",

			"data: {\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"private\",\"reasoning_details\":[{\"index\":0,\"type\":\"reasoning.text\",\"text\":\"private\"}],\"content\":\"Hel\"}}]}\n\n",

			"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\",\"reasoning_details\":[{\"index\":0,\"signature\":\"signature\"}],\"tool_calls\":[{\"index\":0,\"id\":\"call\",\"function\":{\"name\":\"harness\",\"arguments\":\"{\\\"action\\\":\"}}]}}]}\n\n" +
				"data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"note_list\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n" +
				"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":20,\"prompt_tokens_details\":{\"cached_tokens\":60}}}\n\ndata: [DONE]\n\n",
		},
		{
			"anthropic",
			"/messages",

			"event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"role\":\"assistant\",\"content\":[],\"usage\":{\"input_tokens\":30,\"cache_read_input_tokens\":60,\"cache_creation_input_tokens\":10}}}\n\n" +
				"data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n" +
				"data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"private\"}}\n\n" +
				"data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"signature\"}}\n\n" +
				"data: {\"type\":\"content_block_stop\",\"index\":0}\n\n" +
				"data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n" +
				"data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hel\"}}\n\n",

			"data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"lo\"}}\n\n" +
				"data: {\"type\":\"content_block_stop\",\"index\":1}\n\n" +
				"data: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"call\",\"name\":\"harness\",\"input\":{}}}\n\n" +
				"data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"action\\\":\"}}\n\n" +
				"data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"note_list\\\"}\"}}\n\n" +
				"data: {\"type\":\"content_block_stop\",\"index\":2}\n\n" +
				"data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":20}}\n\n" +
				"data: {\"type\":\"message_stop\"}\n\n",
		},
		{
			"gemini",
			"/models/test:streamGenerateContent",

			"data: {\"candidates\":[{\"index\":0,\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"private\",\"thought\":true,\"thoughtSignature\":\"signature\"}]}}]}\n\n" +
				"data: {\"candidates\":[{\"index\":0,\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"Hel\"}]}}]}\n\n",

			"data: {\"candidates\":[{\"index\":0,\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"lo\"}]}}]}\n\n" +
				"data: {\"candidates\":[{\"index\":0,\"finishReason\":\"STOP\",\"content\":{\"role\":\"model\",\"parts\":[{\"functionCall\":{\"name\":\"harness\",\"args\":{\"action\":\"note_list\"}},\"thoughtSignature\":\"signature\"}]}}],\"usageMetadata\":{\"promptTokenCount\":100,\"candidatesTokenCount\":20,\"cachedContentTokenCount\":60}}\n\n",
		},
	}
}
