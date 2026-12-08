package agent

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestInferenceTracesSeparatePurposesAndExplainPreparedPrefixChanges(t *testing.T) {
	fail := false
	engine, agent := testEngine(t, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		if request.ReasoningLevel != "xhigh" {
			t.Fatal("reasoning changed")
		}
		if fail {
			return providers.Result{}, errors.New("private server diagnostic must not be persisted")
		}
		return providers.Result{Text: "done", InputTokens: 100, OutputTokens: 5, CachedTokens: 80, UsageKnown: true, CacheReadKnown: true}, nil
	}))
	request := providers.Request{Config: domain.Provider{ID: "provider", Credential: "private-credential"}, Model: domain.LanguageModel{ID: "model"}, ReasoningLevel: "xhigh", System: "instructions", Messages: []domain.Message{{Role: "user", Content: "original task"}, {Role: "context", Content: "Harness runtime state:\n{}"}}}
	for index := range 4 {
		if index == 1 {
			request.Messages = append(request.Messages, domain.Message{Role: "assistant", Content: "done"})
		}
		if index == 2 {
			request.System = "new instructions"
		}
		if index == 3 {
			fail = true
		}
		result, err := engine.completeModel(context.Background(), agent.ID, "main", request)
		if (err != nil) != (index == 3) {
			t.Fatal(err)
		}
		var trace domain.InferenceTrace
		if err := engine.Store.Load("inference_trace", result.TraceID, &trace); err != nil {
			t.Fatal(err)
		}
		expected := []string{"first_request", "append_only", "configuration_changed", "append_only"}[index]
		if trace.Purpose != "main" || trace.PrefixChange != expected || trace.EstimatedRuntimeTokens == 0 || strings.Contains(JSON(trace), "private-") || strings.Contains(JSON(trace), "server diagnostic") {
			t.Fatal(trace)
		}
		if index == 1 && trace.SharedMessages != 2 {
			t.Fatal("old prepared prefix was not recognized", trace)
		}
		if index == 3 && (trace.Outcome != "failed" || trace.TokensKnown) {
			t.Fatal("failed round was presented as known free usage", trace)
		}
	}
	if _, err := engine.completeModel(context.Background(), agent.ID, "summary", request); err == nil {
		t.Fatal("fixture should fail")
	}
	rows, err := engine.Store.RecentInferenceTraces(agent.ID, 2, 0)
	if err != nil || len(rows) != 2 || rows[0]["purpose"] != "summary" {
		t.Fatal(rows, err)
	}
}
