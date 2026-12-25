package agent

import (
	"context"
	"fmt"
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
	if err := store.PublishModels(provider.ID, model); err != nil {
		t.Fatal(err)
	}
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
	if err := store.PublishModels(provider.ID, domain.LanguageModel{ProviderID: "test:a", ID: "b"}); err == nil {
		t.Fatal("accepted a different account in a discovery result")
	}
	check("user", "high", "high")
	if err := store.PublishModels(provider.ID); err != nil {
		t.Fatal(err)
	}
	check("user", "high", "")
}

func TestAccountModelAllowlistUsesOneSnapshot(t *testing.T) {
	store, err := datastore.Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	engine := &Engine{Store: store}
	if err = store.Save("provider", "a", "", domain.Provider{ID: "a", Kind: "openai"}); err != nil {
		t.Fatal(err)
	}
	var models []domain.LanguageModel
	var ids []string
	for n := range 1000 {
		id := fmt.Sprintf("model:%04d", n)
		ids = append(ids, id)
		models = append(models, domain.LanguageModel{ID: id, ProviderID: "a"})
	}
	if err = store.PublishModels("a", models...); err != nil {
		t.Fatal(err)
	}
	check := func(fail bool) {
		t.Helper()
		before := store.ReadQueryCount()
		_, err := engine.SaveModelPolicy("a", ModelPolicy{Restricted: true, Models: ids})
		if (err != nil) != fail {
			t.Fatal("invalid allowlist result", err)
		}
		if got := store.ReadQueryCount() - before; got != 1 {
			t.Fatalf("1000 entries used %d reads", got)
		}
	}
	check(false)
	ids[999] = "missing"
	check(true)
	got, err := engine.ModelPolicy("a")
	if err != nil || len(got.Models) != 1000 || got.Models[999] != "model:0999" {
		t.Fatal("invalid draft changed active policy", err)
	}
}
