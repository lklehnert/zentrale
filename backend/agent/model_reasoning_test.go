package agent

import (
	"context"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestModelReasoningPersistsAndPropagates(t *testing.T) {
	engine, existing := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) { return providers.Result{}, nil }))
	for _, id := range []string{"main-provider", "approver-provider"} {
		model := domain.LanguageModel{ID: "gpt-5.4", ProviderID: id, Name: "Reasoning", ContextWindow: 128000}
		if err := engine.Store.Save("model", modelResourceID(id, model.ID), id, model); err != nil {
			t.Fatal(err)
		}
	}
	defaults := domain.ModelDefaults{
		Main:     domain.ModelChoice{ProviderID: "main-provider", ModelID: "gpt-5.4"},
		Approver: domain.ModelChoice{ProviderID: "approver-provider", ModelID: "gpt-5.4"},
	}
	if err := engine.SaveModelDefaults(defaults); err != nil {
		t.Fatal(err)
	}
	stored, err := engine.ModelDefaults()
	if err != nil {
		t.Fatal(err)
	}
	if stored.Main.ReasoningLevel != "xhigh" {
		t.Fatalf("defaults: %#v", stored)
	}
	record, err := engine.CreateProjectTaskFor("", existing.ProjectID, "Reasoning agent", domain.ModelChoice{}, ProjectTaskOptions{})
	if err != nil {
		t.Fatal(err)
	}
	if record.ReasoningLevel != "xhigh" || record.ApproverID != "" {
		t.Fatalf("unexpected new conversation: %#v", record)
	}
	stored.Main.ReasoningLevel = "low"
	if err := engine.SaveModelDefaults(stored); err != nil {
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
	if err := engine.SaveModelDefaults(stored); err == nil {
		t.Fatal("invalid reasoning accepted")
	}
}

func TestExplicitReasoningForUnknownModelPersistsAndReachesInference(t *testing.T) {
	engine, existing := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) { return providers.Result{}, nil }))
	for _, id := range []string{"main-provider", "approver-provider"} {
		model := domain.LanguageModel{ID: "custom-reasoner", ProviderID: id, Name: "Custom", ContextWindow: 128000}
		if err := engine.Store.Save("model", modelResourceID(id, model.ID), id, model); err != nil {
			t.Fatal(err)
		}
	}
	defaults := domain.ModelDefaults{
		Main:     domain.ModelChoice{ProviderID: "main-provider", ModelID: "custom-reasoner", ReasoningLevel: "xhigh"},
		Approver: domain.ModelChoice{ProviderID: "approver-provider", ModelID: "custom-reasoner", ReasoningLevel: "medium"},
	}
	if err := engine.SaveModelDefaults(defaults); err != nil {
		t.Fatal(err)
	}
	stored, err := engine.ModelDefaults()
	if err != nil || stored != defaults {
		t.Fatalf("reasoning overrides lost on reload: %#v, %v", stored, err)
	}
	record, err := engine.CreateProjectTaskFor("", existing.ProjectID, "Custom reasoning agent", domain.ModelChoice{}, ProjectTaskOptions{})
	if err != nil {
		t.Fatal(err)
	}
	configuration, err := engine.inferenceConfiguration(context.Background(), record)
	if err != nil || configuration.ReasoningLevel != "xhigh" || record.ApproverID != "" {
		t.Fatalf("inference lost explicit reasoning: %#v, %v", configuration, err)
	}
}
