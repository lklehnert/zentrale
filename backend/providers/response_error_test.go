package providers

import (
	"context"
	"errors"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func TestTerminalResponseErrorsRetainOnlyDiagnosticFields(t *testing.T) {
	for _, fixture := range []struct {
		name, event, code, param, reason, message string
	}{
		{
			"schema error",
			`{"type":"error","error":{"code":"invalid_function_parameters","param":"tools","message":"Invalid schema: null is not an array"}}`,
			"invalid_function_parameters",
			"tools",
			"",
			"Invalid schema",
		},
		{
			"flat error",
			`{"type":"error","code":"invalid_request_error","message":"Unsupported argument"}`,
			"invalid_request_error",
			"",
			"",
			"Unsupported argument",
		},
		{
			"failed response",
			`{"type":"response.failed","response":{"error":{"code":"server_error","message":"Generation failed"},"output":[{"text":"private unfinished output"}]}}`,
			"server_error",
			"",
			"",
			"Generation failed",
		},
		{
			"incomplete response",
			`{"type":"response.incomplete","response":{"incomplete_details":{"reason":"max_output_tokens"},"output":[{"text":"private unfinished output"}]}}`,
			"",
			"",
			"max_output_tokens",
			"",
		},
	} {
		t.Run(fixture.name, func(t *testing.T) {
			result, err := readProviderStream(strings.NewReader("data: "+fixture.event+"\n\n"), streamRequest{protocol: protocolResponses})
			var failure *ResponseError
			if result != nil || !errors.As(err, &failure) {
				t.Fatal(result, err)
			}

			if failure.Code != fixture.code ||
				failure.Param != fixture.param ||
				failure.Reason != fixture.reason ||
				!strings.Contains(failure.Message, fixture.message) {
				t.Fatal(failure)
			}

			if strings.Contains(err.Error(), "private unfinished output") {
				t.Fatal("response content leaked into diagnostic")
			}
		})
	}
}

func TestStreamedOutputLimitsPreserveUsageForAdaptiveRetry(t *testing.T) {
	for _, test := range []struct {
		name, kind, events string
	}{
		{"Responses", "openai", `{"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"},"output":[{"type":"function_call","name":"unfinished"}],"usage":{"input_tokens":31,"output_tokens":73}}}`},
		{"Chat Completions", "openrouter", `{"choices":[{"index":0,"delta":{"content":"partial"},"finish_reason":"length"}]}` + "\n\n" +
			"data: " + `{"usage":{"prompt_tokens":31,"completion_tokens":73}}` + "\n\ndata: [DONE]"},
		{"Anthropic", "anthropic", `{"type":"message_start","message":{"usage":{"input_tokens":31}}}` + "\n\n" +
			"data: " + `{"type":"message_delta","delta":{"stop_reason":"max_tokens"},"usage":{"output_tokens":73}}` + "\n\n" +
			"data: " + `{"type":"message_stop"}`},
		{"Gemini", "gemini", `{"candidates":[{"index":0,"finishReason":"MAX_TOKENS"}],"usageMetadata":{"promptTokenCount":31,"candidatesTokenCount":3,"thoughtsTokenCount":70}}`},
	} {
		t.Run(test.name, func(t *testing.T) {
			client := New()
			calls := 0
			client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
				calls++
				_ = request.Body.Close()
				return fixtureResponse(200, "data: "+test.events+"\n\n"), nil
			})
			client.waitRetry = func(context.Context, time.Duration) error {
				t.Fatal("an output limit must not repeat the same request at the transport layer")
				return nil
			}
			var attempts []domain.InferenceAttempt
			ctx := WithAttemptObserver(t.Context(), func(attempt domain.InferenceAttempt) { attempts = append(attempts, attempt) })
			result, err := client.Complete(ctx, Request{
				Config: domain.Provider{Kind: test.kind, BaseURL: "https://provider.example"},
				Model:  domain.LanguageModel{ID: "test"},
			})
			if !IsOutputLimitError(err) || !result.UsageKnown || result.InputTokens != 31 || result.OutputTokens != 73 ||
				result.Text != "" || len(result.Calls) != 0 || calls != 1 {
				t.Fatalf("unexpected limit handling: %+v, %v, %d calls", result, err, calls)
			}
			if len(attempts) != 1 || attempts[0].Outcome != "output_limit" || attempts[0].OutputTokens != 73 {
				t.Fatal(attempts)
			}
		})
	}
}

func TestResponseDiagnosticRedactsCredentialsBeforeTruncationAndDoesNotRetry(t *testing.T) {
	for _, format := range []string{"sse", "json"} {
		t.Run(format, func(t *testing.T) {
			client, attempts := New(), 0
			secret := "credential-that-must-not-leak"
			client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
				attempts++
				_ = request.Body.Close()
				message := strings.Repeat("x", 1990) + secret + strings.Repeat("x", 100)
				envelope := map[string]any{
					"type": "error",
					"error": map[string]any{
						"code":    "invalid_request_error",
						"message": message,
					},
				}

				if format == "json" {
					envelope["status"] = "failed"
					return fixtureResponse(200, encodeWire(envelope)), nil
				}

				return fixtureResponse(200, "data: "+encodeWire(envelope)+"\n\n"), nil
			})

			_, err := client.Complete(context.Background(), Request{
				Config: domain.Provider{
					Kind:    "openai",
					BaseURL: "https://provider.example",
					OAuth: &domain.OAuthTokens{
						AccessToken: secret,
					},
				},
				Model: domain.LanguageModel{ID: "test"},
			})

			var failure *ResponseError
			if !errors.As(err, &failure) || attempts != 1 || strings.Contains(err.Error(), "credential-") {
				t.Fatal(err, attempts)
			}

			if len([]rune(failure.Message)) > 2001 {
				t.Fatal("unbounded provider diagnostic")
			}
		})
	}
}
