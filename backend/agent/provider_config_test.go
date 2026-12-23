package agent

import (
	"io"
	"net/http"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestSubscriptionProviderPreservesStoredKey(t *testing.T) {
	engine, _ := testEngine(t, nil)
	engine.Catalog.HTTP = &http.Client{Transport: concurrencyTransport(func(r *http.Request) (*http.Response, error) {
		return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(`{"data":[{"id":"lebrel/deepseek-v4.1-flash-uncensored"}]}`)), Header: http.Header{}}, nil
	})}
	for _, kind := range []string{"lebrel", "redpill", "nearai", "computecheap", "privatemode"} {
		input := domain.Provider{Name: "Test", Kind: kind}
		if _, err := engine.SaveProvider(input); err == nil {
			t.Fatal("missing API key accepted", kind)
		}
	}
	saved, err := engine.SaveProvider(domain.Provider{Name: "Lebrel", Kind: "lebrel", Credential: "  test-key ", BillingMode: "fixed"})
	if err != nil || saved.Credential != "" || !saved.Connected {
		t.Fatal(saved, err)
	}
	saved.Name = "Personal subscription"
	edited, err := engine.SaveProvider(saved)
	if err != nil || edited.BillingMode != "fixed" || !edited.Connected || edited.Credential != "" {
		t.Fatal(edited, err)
	}
	var stored domain.Provider
	if err := engine.loadProvider(edited.ID, &stored); err != nil || stored.Credential != "test-key" {
		t.Error("stored API key lost during edit", err)
	}
	edited.Kind = "nearai"
	edited.BaseURL = ""
	if _, err := engine.SaveProvider(edited); err == nil {
		t.Fatal("reused a credential with a different provider")
	}
}
