package agent

import (
	"context"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestRevokedModelPresetStopsInference(t *testing.T) {
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Error("a revoked choice reached the provider")
		return providers.Result{}, nil
	}))
	choice := agentModelChoice(record)
	if err := engine.SaveModelPresetPolicy(ProjectModels, ModelPresetPolicy{Presets: []domain.ModelChoice{}}); err != nil {
		t.Fatal(err)
	}
	request := providers.Request{
		Config: domain.Provider{ID: choice.ProviderID}, Model: domain.LanguageModel{ID: choice.ModelID},
		ReasoningLevel: choice.ReasoningLevel,
	}
	if _, err := engine.completeModel(context.Background(), record.ID, "agent", request); err == nil || !strings.Contains(err.Error(), "not enabled") {
		t.Fatalf("revoked preset reached inference: %v", err)
	}
}

func TestModelSelectionUsesOneSnapshot(t *testing.T) {
	store, err := datastore.Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	engine := &Engine{Store: store}
	provider := domain.Provider{ID: "test", Kind: "openai"}
	model := domain.LanguageModel{ID: "a:b", ProviderID: provider.ID, ReasoningLevels: []string{"low", "high"}}
	save := func(kind, id string, v any) {
		t.Helper()
		if err := store.Save(kind, id, "", v); err != nil {
			t.Fatal(err)
		}
	}
	save("provider", provider.ID, provider)
	save("model", "test:a:b", model)
	choice := domain.ModelChoice{ProviderID: provider.ID, ModelID: model.ID}
	released := choice
	released.ReasoningLevel = "low"
	policy := domain.ModelPresetPolicy{Configured: true, Presets: []domain.ModelChoice{released}}
	if err := store.SaveModelPolicy(ChatModels, policy); err != nil {
		t.Fatal(err)
	}
	check := func(user, requested, want string) {
		t.Helper()
		choice.ReasoningLevel = requested
		before := store.ReadQueryCount()
		got, err := engine.resolveScopedChoice(ChatModels, user, choice, "main")
		if count := store.ReadQueryCount() - before; count != 1 {
			t.Fatalf("expected one read, got %d", count)
		}
		if (want == "" && err == nil) || (want != "" && (err != nil || got.ReasoningLevel != want)) {
			t.Fatalf("user %q effort %q: got %v, %v, want %q (empty means denied)", user, requested, got, err, want)
		}
	}
	check("user", "", "low")
	check("user", "high", "high")
	check("user", "medium", "")
	policy.Presets = nil
	if err := store.SaveModelPolicy(ChatModels, policy); err != nil {
		t.Fatal(err)
	}
	check("user", "high", "")
	provider.OwnerID = "user"
	save("provider", provider.ID, provider)
	check("other", "high", "")
	check("user", "high", "high")
	if _, err := engine.globalModel(choice); err == nil {
		t.Fatal("personal provider used as an installation default")
	}
	save("model_policy", provider.ID, ModelPolicy{Restricted: true})
	check("user", "high", "")
	save("model_policy", provider.ID, ModelPolicy{Restricted: true, Models: []string{model.ID}})
	check("user", "high", "high")
	provider.AuthMode = "oauth"
	save("provider", provider.ID, provider)
	check("user", "high", "")
	provider.Connected = true
	save("provider", provider.ID, provider)
	check("user", "high", "high")
	save("model", "test:a:b", domain.LanguageModel{ProviderID: "test:a", ID: "b"})
	check("user", "high", "")
}
