package agent

import (
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

// testCatalogProvider adds a global provider with one catalog model.
func testCatalogProvider(t *testing.T, engine *Engine, providerID string) domain.ModelChoice {
	t.Helper()

	provider := domain.Provider{ID: providerID, Kind: "openai", Name: providerID}
	if err := engine.Store.Save("provider", provider.ID, "", provider); err != nil {
		t.Fatal(err)
	}

	model := domain.LanguageModel{
		ID: "test", ProviderID: providerID, Name: "Test", ContextWindow: 128000,
	}
	if err := engine.Store.Save("model", modelResourceID(providerID, model.ID), providerID, model); err != nil {
		t.Fatal(err)
	}

	return domain.ModelChoice{ProviderID: providerID, ModelID: model.ID}
}

func TestSavePolicyHandoverValidatesTheGlobalChoice(t *testing.T) {
	engine, _ := restartTestEngine(t, &policyTestProvider{})

	personal := domain.Provider{ID: "personal", Kind: "openai", Name: "Personal", OwnerID: "member"}
	if err := engine.Store.Save("provider", personal.ID, "", personal); err != nil {
		t.Fatal(err)
	}
	personalModel := domain.LanguageModel{
		ID: "test", ProviderID: personal.ID, Name: "Test", ContextWindow: 128000,
	}
	if err := engine.Store.Save("model", modelResourceID(personal.ID, personalModel.ID), personal.ID, personalModel); err != nil {
		t.Fatal(err)
	}

	cases := []struct {
		name   string
		choice domain.ModelChoice
		want   string
	}{
		{name: "personal provider", choice: domain.ModelChoice{ProviderID: personal.ID, ModelID: personalModel.ID}, want: "not available"},
		{name: "unknown model", choice: domain.ModelChoice{ProviderID: "approver-provider", ModelID: "missing"}, want: "catalog"},
	}
	for _, test := range cases {
		err := engine.SavePolicyHandover(domain.PolicyHandoverSettings{Model: test.choice})
		if err == nil || !strings.Contains(err.Error(), test.want) {
			t.Fatalf("%s: error = %v, want %q", test.name, err, test.want)
		}
	}

	configured := testCatalogProvider(t, engine, "handover-provider")
	if err := engine.SavePolicyHandover(domain.PolicyHandoverSettings{Model: configured}); err != nil {
		t.Fatal(err)
	}
	if settings, err := engine.PolicyHandoverSettings(); err != nil || settings.Model != configured {
		t.Fatalf("saved settings = %+v, %v", settings, err)
	}

	if err := engine.SavePolicyHandover(domain.PolicyHandoverSettings{}); err != nil {
		t.Fatal(err)
	}
	if settings, err := engine.PolicyHandoverSettings(); err != nil || settings.Model.ModelID != "" {
		t.Fatalf("cleared settings = %+v, %v", settings, err)
	}
}
