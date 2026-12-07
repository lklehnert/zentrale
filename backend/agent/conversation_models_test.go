package agent

import (
	"context"
	"errors"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestConversationModelsRejectStalePreparedRequest(t *testing.T) {
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Fatal("stale selection reached the provider")
		return providers.Result{}, nil
	}))
	ctx := withConversationModelSnapshot(context.Background(), record)
	configuration, err := engine.inferenceConfiguration(ctx, record)
	if err != nil {
		t.Fatal(err)
	}
	next := domain.ModelChoice{ProviderID: "approver-provider", ModelID: "test"}
	if err := engine.SetConversationModel(record.ID, "main", next); err != nil {
		t.Fatal(err)
	}
	request := providers.Request{Config: configuration.Provider, Model: configuration.Model, ReasoningLevel: configuration.ReasoningLevel}
	if _, _, err := engine.completeVisible(ctx, record.ID, request); !errors.Is(err, errConversationModelChanged) {
		t.Fatalf("stale prepared request returned %v", err)
	}
}
