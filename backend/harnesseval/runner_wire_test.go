package harnesseval

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

type wireFixtureKey struct{}

type wireFixture struct {
	request providers.Request
	result  providers.Result
}

type scriptedWireClient struct {
	models *scriptedModels
	client *providers.HTTPClient
}

func (client scriptedWireClient) Complete(ctx context.Context, request providers.Request) (providers.Result, error) {
	result, err := client.models.Complete(ctx, request)
	if err != nil {
		return result, err
	}
	request.Config.ResponsesTransport = "http"
	return client.client.Complete(context.WithValue(ctx, wireFixtureKey{}, wireFixture{request, result}), request)
}

type wireFixtureTransport struct{}

func (wireFixtureTransport) RoundTrip(request *http.Request) (*http.Response, error) {
	fixture, ok := request.Context().Value(wireFixtureKey{}).(wireFixture)
	if !ok {
		return nil, fmt.Errorf("missing local model fixture")
	}
	defer request.Body.Close()
	var body map[string]any
	if err := json.NewDecoder(request.Body).Decode(&body); err != nil {
		return nil, err
	}
	response, err := fixture.response(request.URL.Path, body)
	if err != nil {
		return nil, err
	}
	return &http.Response{StatusCode: http.StatusOK, Header: http.Header{"Content-Type": {"application/json"}},
		Body: io.NopCloser(strings.NewReader(agent.JSON(response))), Request: request}, nil
}

func (fixture wireFixture) response(endpoint string, body map[string]any) (map[string]any, error) {
	var priorCallResult bool
	for _, message := range fixture.request.Messages {
		priorCallResult = priorCallResult || message.Role == "tool"
	}
	var wire any
	if fixture.result.Wire != "" {
		if err := json.Unmarshal([]byte(fixture.result.Wire), &wire); err != nil {
			return nil, err
		}
	}
	var response map[string]any
	var expectedEndpoint, input, resultMarker string
	text := fixture.result.Text
	switch fixture.request.Config.Kind {
	case "openai":
		expectedEndpoint, input, resultMarker = "/responses", "input", "function_call_output"
		if wire == nil {
			wire = []any{map[string]any{"type": "message", "role": "assistant", "content": []any{map[string]any{"type": "output_text", "text": text}}}}
		}
		response = map[string]any{"status": "completed", "output": wire,
			"usage": map[string]any{"input_tokens": 50, "output_tokens": 10, "input_tokens_details": map[string]int{"cached_tokens": 5}}}
	case "anthropic":
		expectedEndpoint, input, resultMarker = "/messages", "messages", "tool_result"
		if wire == nil {
			wire = []any{map[string]any{"type": "text", "text": text}}
		}
		response = map[string]any{"content": wire,
			"usage": map[string]int{"input_tokens": 45, "cache_read_input_tokens": 5, "output_tokens": 10}}
	case "gemini":
		expectedEndpoint, input, resultMarker = ":streamGenerateContent", "contents", "functionResponse"
		if fixture.request.OnText == nil {
			expectedEndpoint = ":generateContent"
		}
		if wire == nil {
			wire = map[string]any{"role": "model", "parts": []any{map[string]any{"text": text}}}
		}
		response = map[string]any{"candidates": []any{map[string]any{"content": wire, "finishReason": "STOP"}},
			"usageMetadata": map[string]int{"promptTokenCount": 50, "candidatesTokenCount": 10, "cachedContentTokenCount": 5}}
	default:
		expectedEndpoint, input, resultMarker = "/chat/completions", "messages", "tool_call_id"
		message, _ := wire.(map[string]any)
		if message == nil {
			message = map[string]any{"content": text}
		}
		message["role"] = "assistant"
		response = map[string]any{"choices": []any{map[string]any{"message": message}},
			"usage": map[string]any{"prompt_tokens": 50, "completion_tokens": 10, "prompt_tokens_details": map[string]int{"cached_tokens": 5}}}
	}
	if !strings.HasSuffix(endpoint, expectedEndpoint) || body[input] == nil || body["tools"] == nil ||
		(priorCallResult && !strings.Contains(agent.JSON(body[input]), `"`+resultMarker+`"`)) {
		return nil, fmt.Errorf("%s did not serialize its tools or continuation at %s", fixture.request.Config.Kind, endpoint)
	}
	return response, nil
}

func TestDelegationThroughProviderAdaptersKeepsNativeToolContinuations(t *testing.T) {
	store := evaluationStore(t)
	plan := Plan{MachineID: "eval-machine", Cases: []string{"delegated-workdir"}, RunTimeoutSeconds: 30,
		Approver: domain.ModelChoice{ProviderID: "approver", ModelID: "fixture"}}
	for _, kind := range []string{"openai", "anthropic", "gemini", "mistral", "openrouter", "litellm", "opencode"} {
		plan.Models = append(plan.Models, domain.ModelChoice{ProviderID: kind, ModelID: "fixture"})
	}
	client := providers.New()
	client.HTTP.Transport = wireFixtureTransport{}
	models := scriptedWireClient{models: &scriptedModels{turns: map[string]int{}}, client: client}
	report, err := Run(t.Context(), store, models, plan)
	if err != nil || len(report.Runs) != len(plan.Models) {
		t.Fatal(report, err)
	}
	for _, run := range report.Runs {
		if !run.Passed || run.CleanupError != "" || run.Purposes["goal_review"] != 1 ||
			run.SubagentUsage.RequestCount != 2 || run.Purposes["main"] != 7 ||
			run.TotalUsage.CacheReadTokens != run.ModelRequests*5 {
			t.Errorf("%s native continuation failed: %+v", run.ProviderKind, run)
		}
	}
}
