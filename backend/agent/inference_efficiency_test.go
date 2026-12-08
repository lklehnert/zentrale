package agent

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestAuxiliaryInferenceTraceDoesNotRetainProviderText(t *testing.T) {
	engine, record := testEngine(t, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		if request.ReasoningLevel != "xhigh" {
			t.Fatal("reasoning changed")
		}
		return providers.Result{}, errors.New("private server diagnostic must not be persisted")
	}))
	request := providers.Request{
		Config: domain.Provider{ID: "provider", Credential: "private-credential"},
		Model:  domain.LanguageModel{ID: "model"}, ReasoningLevel: "xhigh",
		System: "instructions", Messages: []domain.Message{{Role: "user", Content: "private-prompt"}},
	}
	result, err := engine.completeModel(t.Context(), record.ID, "humanizer", request)
	if err == nil {
		t.Fatal("fixture should fail")
	}
	var trace domain.InferenceTrace
	if err := engine.Store.Load("inference_trace", result.TraceID, &trace); err != nil {
		t.Fatal(err)
	}
	if trace.Purpose != "humanizer" || trace.Outcome != "failed" || trace.TokensKnown || trace.EstimatedConversationTokens == 0 ||
		strings.Contains(JSON(trace), "private-") || strings.Contains(JSON(trace), "server diagnostic") {
		t.Fatal(trace)
	}
}
