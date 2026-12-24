package providers

import (
	"io"
	"net/http"
	"strings"
	"testing"
)

func TestResponsesRecognizeEventStreamsWithoutReliableHeaders(t *testing.T) {
	completed := `{"output":[{"type":"message","content":[{"type":"output_text","text":"Ready"}]},{"type":"function_call","call_id":"call-1","name":"harness","arguments":"{}"}],"usage":{"input_tokens":12}}`

	for _, contentType := range []string{
		"",
		"application/json",
		"text/plain; charset=utf-8",
		"Text/Event-Stream; charset=utf-8",
	} {
		for _, prefix := range []string{"", "\xef\xbb\xbf", ": keepalive\r\n\r\n"} {
			t.Run(contentType+"/"+prefix, func(t *testing.T) {
				body := prefix + "event: response.completed\r\ndata: {\"response\":" + completed + "}\r\n\r\n"
				response := &http.Response{
					StatusCode: http.StatusOK,
					Header: http.Header{
						"Content-Type": []string{
							contentType,
						},
					},
					Body: io.NopCloser(strings.NewReader(body)),
				}

				result, err := decodeProviderResponse(response, protocolResponses)
				if err != nil {
					t.Fatal(err)
				}

				if len(asArray(result["output"])) != 2 ||
					asObject(result["usage"])["input_tokens"] != float64(12) {
					t.Fatalf("incomplete response: %v", result)
				}
			})
		}
	}
}

func TestJSONResponsesAndHTTPFailuresRemainDistinct(t *testing.T) {
	for _, test := range []struct {
		status    int
		body      string
		wantError string
	}{
		{200, ` {"output":[]}`, ""},
		{200, "error from gateway", "invalid provider JSON"},
		{502, "event: error\ndata: {}\n\n", "provider HTTP 502"},
		{200, "event: response.failed\ndata: {}\n\n", "did not complete"},
		{200, "data: {\"type\":\"response.created\"}\n\n", "ended before completion"},
	} {
		response := &http.Response{
			StatusCode: test.status,
			Header:     make(http.Header),
			Body:       io.NopCloser(strings.NewReader(test.body)),
		}

		_, err := decodeProviderResponse(response, protocolResponses)
		if test.wantError == "" &&
			err != nil ||
			test.wantError != "" &&
				(err == nil ||
					!strings.Contains(err.Error(), test.wantError)) {
			t.Fatalf("status %d: %v", test.status, err)
		}
	}
}

func TestProviderBadRequestDisplaysContextCategoryWithoutResponseText(t *testing.T) {
	for _, test := range []struct {
		name, body, want string
	}{
		{"typed router error", `{"error":{"code":400,"message":"private input","metadata":{"error_type":"context_length_exceeded"}}}`, "context length exceeded"},
		{"router message", `{"error":{"code":400,"message":"This model's maximum context length is 4096 tokens. private input"}}`, "context length exceeded"},
		{"text code", `{"error":{"code":"context_length_exceeded","message":"private input"}}`, "context length exceeded"},
		{"messages context limit", `{"error":{"type":"invalid_request_error","message":"prompt is too long: private input"}}`, "context length exceeded"},
		{"gemini context limit", `{"error":{"code":400,"status":"INVALID_ARGUMENT","message":"The input token count (90000) exceeds the maximum number of tokens allowed (65536)."}}`, "context length exceeded"},
		{"unknown bad request", `{"error":{"code":"private input","param":"private input","message":"private input"}}`, "bad request"},
		{"typed policy decision", `{"error":{"code":"cyber_policy","message":"maximum context length private input"}}`, "cyber_policy"},
	} {
		t.Run(test.name, func(t *testing.T) {
			failure := providerHTTPFailure(&http.Response{
				StatusCode: http.StatusBadRequest,
				Body:       io.NopCloser(strings.NewReader(test.body)),
			})
			if message := failure.Error(); !strings.Contains(message, test.want) || strings.Contains(message, "private input") {
				t.Fatalf("unexpected diagnostic: %q", message)
			}
			if IsCyberPolicyError(failure) != (test.want == "cyber_policy") {
				t.Fatalf("bad request changed retry or policy classification: %v", failure)
			}
		})
	}
}
