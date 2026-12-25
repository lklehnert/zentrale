package codexproxy

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"slices"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestProviderWebRouting(t *testing.T) {
	for _, test := range []struct {
		kind, endpoint, auth string
		want                 webProvider
	}{
		{"openai", "https://api.openai.com/v1", "api", webOpenAIResponses},
		{"openai", "", "device", webCodexSearch},
		{"openai", "https://chatgpt.com/backend-api/codex", "device", webCodexSearch},
		{"openrouter", "https://openrouter.ai/api/v1/", "browser", webOpenRouter},
		{"openai", "https://gateway.example/v1", "api", webFallback},
		{"openrouter", "https://gateway.example/v1", "api", webFallback},
		{"opencode", "https://opencode.ai/zen/v1", "api", webFallback},
		{"litellm", "https://gateway.example/v1", "api", webFallback},
	} {
		session := Session{EnableWeb: true, Model: domain.LanguageModel{ID: "provider-model-alias"}, Provider: domain.Provider{
			Kind: test.kind, BaseURL: test.endpoint, AuthMode: test.auth, Credential: "fixture",
		}}
		if got := session.webProvider(); got != test.want {
			t.Errorf("%s %s selected web mode %d, want %d", test.kind, test.endpoint, got, test.want)
		}
	}
}

func TestOpenRouterWebPreservesResponsesStreamAndOtherParameters(t *testing.T) {
	const key = "fixture-provider-key"
	const event = "data: {\"type\":\"response.completed\"}\n\n"
	type forwardedRequest struct {
		Tools    []struct{ Type string }
		Provider struct{ ZDR bool }
		Store    *bool
		Cache    string `json:"prompt_cache_key"`
	}
	requests := make(chan forwardedRequest, 3)
	upstream := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		if request.URL.Path != "/api/v1/responses" || request.Header.Get("Authorization") != "Bearer "+key ||
			request.Header.Get("X-Session-Id") != "fixture-session" {
			t.Error("proxy changed the provider route or session headers")
		}
		var data forwardedRequest
		if err := json.NewDecoder(request.Body).Decode(&data); err != nil {
			t.Error(err)
		}
		requests <- data
		writer.Header().Set("Content-Type", "text/event-stream")
		fmt.Fprint(writer, event)
	}))
	defer upstream.Close()
	target, err := url.Parse(upstream.URL + "/api/v1")
	if err != nil {
		t.Fatal(err)
	}
	handler := responsesHandler(target, Session{Provider: domain.Provider{Kind: "openrouter", Credential: key}, EnableWeb: true, CacheKey: "fixture-session"}, key, http.DefaultTransport)
	for _, test := range []struct {
		body string
		key  string
		code int
	}{
		{`{"tools":[{"type":"function","name":"read_file"}],"prompt_cache_key":"fixture-cache"}`, key, http.StatusOK},
		{`{"tools":[],"prompt_cache_key":"fixture-cache"}`, key, http.StatusOK},
		{`{"tools":[{"type":"function"}]}`, "wrong", http.StatusUnauthorized},
	} {
		request := httptest.NewRequest(http.MethodPost, "/responses", strings.NewReader(test.body))
		request.Header.Set("Authorization", "Bearer "+test.key)
		request.Header.Set("X-Session-Id", "fixture-session")
		response := httptest.NewRecorder()
		handler.ServeHTTP(response, request)
		if response.Code != test.code {
			t.Fatalf("got %d, want %d", response.Code, test.code)
		}
		if test.code == http.StatusOK {
			body, err := io.ReadAll(response.Result().Body)
			if err != nil || string(body) != event || response.Header().Get("Content-Type") != "text/event-stream" {
				t.Fatalf("unexpected stream %q: %v", body, err)
			}
		}
	}
	if got := len(requests); got != 2 {
		t.Fatalf("got %d upstream requests, want 2", got)
	}
	main, review := <-requests, <-requests
	if !review.Provider.ZDR || !main.Provider.ZDR || main.Store == nil || *main.Store {
		t.Fatal("missing OpenRouter privacy controls")
	}
	if len(review.Tools) != 0 {
		t.Fatalf("the reviewer received hosted tools: %+v", review.Tools)
	}
	var names []string
	for _, tool := range main.Tools {
		names = append(names, tool.Type)
	}
	if !slices.Equal(names, []string{"function", "openrouter:web_search", "openrouter:web_fetch"}) || main.Cache != "fixture-cache" {
		t.Fatalf("unexpected native tools or caching fields: %+v", main)
	}
}

func TestResponsesPrivacyWithoutWebTools(t *testing.T) {
	for _, kind := range []string{"openrouter", "litellm"} {
		for _, side := range []bool{false, true} {
			t.Run(fmt.Sprintf("%s/side=%t", kind, side), func(t *testing.T) {
				upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
					if r.Header.Get("Authorization") != "Bearer account" {
						t.Error("wrong upstream credential")
					}
					var fields wireObject
					if err := json.NewDecoder(r.Body).Decode(&fields); err != nil {
						t.Error(err)
					}
					if kind == "openrouter" && (wireMap(fields["provider"])["zdr"] != true || fields["store"] != false) {
						t.Error("ZDR was overridden")
					}
					if kind == "litellm" && (fields["no-log"] != true || r.Header.Get("X-LiteLLM-Enable-Message-Redaction") != "true") {
						t.Error("proxy logging enabled")
					}
					if side && (fields["tools"] != nil || fields["tool_choice"] != nil || fields["parallel_tool_calls"] != nil) {
						t.Error("transcript-only session offered tools")
					} else if !side && len(wireArray(fields["tools"])) != 1 {
						t.Error("unexpected web tools")
					}
					w.WriteHeader(http.StatusNoContent)
				}))
				defer upstream.Close()
				var spec launch
				closeEndpoint, err := serveSession(t.Context(), Session{Side: side, Provider: domain.Provider{Kind: kind, Credential: "account", BaseURL: upstream.URL}}, &spec)
				if err != nil {
					t.Fatal(err)
				}
				defer closeEndpoint()
				token := spec.Token
				client := bridgeClient(t, spec.Bridge)
				if token == "account" {
					t.Fatal("upstream credential exposed to App Server")
				}
				req, err := http.NewRequest("POST", "http://127.0.0.1/responses", strings.NewReader(`{"tool_choice":"auto","parallel_tool_calls":true,"tools":[{"type":"function"}],"store":true,"provider":{"zdr":false},"no-log":false}`))
				if err != nil {
					t.Fatal(err)
				}
				req.Header.Set("Authorization", "Bearer "+token)
				resp, err := client.Do(req)
				if err != nil {
					t.Fatal(err)
				}
				defer resp.Body.Close()
				if resp.StatusCode != http.StatusNoContent {
					t.Fatal(resp.StatusCode)
				}
			})
		}
	}
}

func TestGuardianDoesNotAcquireSearchOrChangeTheMainRequest(t *testing.T) {
	const body = `{"model":"main","tools":[{"type":"function"}],"reasoning":{"effort":"high","summary":"auto"},"store":true}`
	session := Session{Provider: domain.Provider{Kind: "openrouter"}, Model: domain.LanguageModel{ID: "main"}}
	for _, test := range []struct {
		role, review, effort, model, want string
		tools                             int
	}{
		{"guardian", "", "", "main", "high", 1},
		{"guardian", "", "low", "main", "low", 1},
		{"guardian", "review", "default", "review", "", 1},
		{"", "review", "low", "main", "high", 3},
	} {
		session.ReviewerModelID, session.ReviewerEffort = test.review, test.effort
		request := httptest.NewRequest("POST", "/responses", strings.NewReader(body))
		request.Header.Set("X-Openai-Subagent", test.role)
		if err := prepareResponsesRequest(request, session.policy(request, true)); err != nil {
			t.Fatal(err)
		}
		var reply struct {
			Model     string
			Reasoning struct{ Effort, Summary string }
			Tools     []json.RawMessage
			Store     bool
			Provider  struct{ ZDR bool }
		}
		if err := json.NewDecoder(request.Body).Decode(&reply); err != nil {
			t.Fatal(err)
		}
		request.Body.Close()
		if reply.Model != test.model || reply.Reasoning.Effort != test.want || reply.Reasoning.Summary != "auto" || len(reply.Tools) != test.tools || reply.Store || !reply.Provider.ZDR {
			t.Fatalf("role %q: %+v", test.role, reply)
		}
	}
}
