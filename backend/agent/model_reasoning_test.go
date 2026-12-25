package agent

import (
	"context"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func setReasoningDefaults(engine *Engine, revision int, defaults domain.ModelDefaults) error {
	return engine.SaveModelPresetPolicy(ModelPresetPolicy{Revision: revision, Presets: []domain.ModelChoice{defaults.Main, defaults.Approver}, Defaults: defaults})
}

func TestModelReasoningPersistsAndPropagates(t *testing.T) {
	engine, existing := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) { return providers.Result{}, nil }))
	for _, id := range []string{"main-provider", "approver-provider"} {
		model := domain.LanguageModel{ID: "gpt-5.4", ProviderID: id, Name: "Reasoning", ContextWindow: 128000}
		if err := engine.Store.PublishModels(id, model); err != nil {
			t.Fatal(err)
		}
	}
	defaults := domain.ModelDefaults{
		Main:     domain.ModelChoice{ProviderID: "main-provider", ModelID: "gpt-5.4"},
		Approver: domain.ModelChoice{ProviderID: "approver-provider", ModelID: "gpt-5.4"},
	}
	if err := setReasoningDefaults(engine, 0, defaults); err != nil {
		t.Fatal(err)
	}
	policy, err := engine.ModelPresetPolicy()
	stored := policy.Defaults
	if err != nil {
		t.Fatal(err)
	}
	if stored.Main.ReasoningLevel != "xhigh" {
		t.Fatalf("defaults: %#v", stored)
	}
	record, err := engine.CreateConversation(domain.InitialUserID, ConversationOptions{Name: "Reasoning agent", WorkspaceID: existing.ProjectID})
	if err != nil {
		t.Fatal(err)
	}
	if record.ReasoningLevel != "xhigh" || record.ApproverID != "" {
		t.Fatalf("unexpected new conversation: %#v", record)
	}
	stored.Main.ReasoningLevel = "low"
	if err := setReasoningDefaults(engine, 1, stored); err != nil {
		t.Fatal(err)
	}
	configuration, err := engine.inferenceConfiguration(context.Background(), record)
	if err != nil {
		t.Fatal(err)
	}
	if configuration.ReasoningLevel != "xhigh" {
		t.Fatal("changing defaults changed existing agent")
	}
	stored.Main.ReasoningLevel = "invalid"
	if err := setReasoningDefaults(engine, 2, stored); err == nil {
		t.Fatal("invalid reasoning accepted")
	}
}

func TestExplicitReasoningForUnknownModelPersistsAndReachesInference(t *testing.T) {
	engine, existing := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) { return providers.Result{}, nil }))
	for _, id := range []string{"main-provider", "approver-provider"} {
		model := domain.LanguageModel{ID: "custom-reasoner", ProviderID: id, Name: "Custom", ContextWindow: 128000}
		if err := engine.Store.PublishModels(id, model); err != nil {
			t.Fatal(err)
		}
	}
	defaults := domain.ModelDefaults{
		Main:     domain.ModelChoice{ProviderID: "main-provider", ModelID: "custom-reasoner", ReasoningLevel: "xhigh"},
		Approver: domain.ModelChoice{ProviderID: "approver-provider", ModelID: "custom-reasoner", ReasoningLevel: "medium"},
	}
	if err := setReasoningDefaults(engine, 0, defaults); err != nil {
		t.Fatal(err)
	}
	policy, err := engine.ModelPresetPolicy()
	stored := policy.Defaults
	if err != nil || stored != defaults {
		t.Fatalf("reasoning overrides lost on reload: %#v, %v", stored, err)
	}
	record, err := engine.CreateConversation(domain.InitialUserID, ConversationOptions{Name: "Custom reasoning agent", WorkspaceID: existing.ProjectID})
	if err != nil {
		t.Fatal(err)
	}
	configuration, err := engine.inferenceConfiguration(context.Background(), record)
	if err != nil || configuration.ReasoningLevel != "xhigh" || record.ApproverID != "" {
		t.Fatalf("inference lost explicit reasoning: %#v, %v", configuration, err)
	}
}
