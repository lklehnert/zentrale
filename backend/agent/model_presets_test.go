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
	if err := engine.SaveModelPresetPolicy(ModelPresetPolicy{Presets: []domain.ModelChoice{}}); err != nil {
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
	if err := store.SaveModelPolicy(policy); err != nil {
		t.Fatal(err)
	}
	check := func(user, requested, want string) {
		t.Helper()
		choice.ReasoningLevel = requested
		before := store.ReadQueryCount()
		got, err := engine.resolveChoice(user, choice, "main")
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
	policy.Revision++
	policy.Presets = nil
	if err := store.SaveModelPolicy(policy); err != nil {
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

func TestReleasePolicyUsesOneSnapshotAcrossAccounts(t *testing.T) {
	store, err := datastore.Open("")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	engine := &Engine{Store: store}
	var draft ModelPresetPolicy
	for _, account := range []string{"a", "b"} {
		if err := store.Save("provider", account, "", domain.Provider{ID: account, Kind: "openai"}); err != nil {
			t.Fatal(err)
		}
		models := make([]domain.LanguageModel, 500)
		allow := ModelPolicy{Restricted: true}
		for n := range models {
			id := fmt.Sprintf("model:%04d", n)
			models[n] = domain.LanguageModel{ID: id, ProviderID: account, ReasoningLevels: []string{"low", "high"}}
			draft.Presets = append(draft.Presets, domain.ModelChoice{ProviderID: account, ModelID: id})
			allow.Models = append(allow.Models, id)
		}
		if err := store.PublishModels(account, models...); err != nil {
			t.Fatal(err)
		}
		if _, err := engine.SaveModelPolicy(account, allow); err != nil {
			t.Fatal(err)
		}
	}
	draft.Defaults = domain.ModelDefaults{Main: draft.Presets[0], Approver: draft.Presets[999]}
	save := func(denied bool) {
		t.Helper()
		before := store.ReadQueryCount()
		err := engine.SaveModelPresetPolicy(draft)
		if (err != nil) != denied {
			t.Fatal("unexpected authorization result", denied, err)
		}
		if n := store.ReadQueryCount() - before; n != 1 {
			t.Fatalf("1000 releases and both defaults used %d reads", n)
		}
	}
	save(false)
	current, err := store.ModelPolicy()
	if err != nil || len(current.Presets) != 1000 || current.Defaults.Main.ReasoningLevel != "high" || current.Defaults.Approver.ReasoningLevel != "low" {
		t.Fatal("missing or misplaced release", err, current.Defaults)
	}
	if _, err := engine.SaveModelPolicy("b", ModelPolicy{Restricted: true, Models: []string{"model:0499"}}); err != nil {
		t.Fatal(err)
	}
	draft.Revision = current.Revision
	save(true)
	after, err := store.ModelPolicy()
	if err != nil || after.Revision != current.Revision {
		t.Fatal("invalid draft replaced live policy", err)
	}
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
