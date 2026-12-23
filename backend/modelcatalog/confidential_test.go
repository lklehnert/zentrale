package modelcatalog

import (
	"io"
	"net/http"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

type fixedCatalogTransport func(*http.Request) (*http.Response, error)

func (f fixedCatalogTransport) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestConfidentialModelCatalog(t *testing.T) {
	for _, tc := range []struct {
		kind, endpoint, entries string
		size                    int
	}{
		{"redpill", "https://api.redpill.ai/v1/models?zdr=true", `
  {"id":"chat","is_tee":true,"providers":["phala"],"supported_endpoints":["/v1/chat/completions"],"output_modalities":["text"]},
  {"id":"chat-open","name":"Chat","uncensored":true,"is_tee":true,"providers":["phala"],"supported_endpoints":["/v1/chat/completions"],"output_modalities":["text"]},
  {"id":"other","is_tee":false,"providers":["phala"],"supported_endpoints":["/v1/chat/completions"],"output_modalities":["text"]},
  {"id":"routed","is_tee":true,"providers":["other"],"supported_endpoints":["/v1/chat/completions"],"output_modalities":["text"]}`, 2},
		{"nearai", "https://cloud-api.near.ai/v1/models", `
  {"id":"model","owned_by":"nearai","output_modalities":["text"],"supported_features":["tools"]},
  {"id":"model-abliterated","owned_by":"nearai","output_modalities":["text"],"supported_features":["tools"]},
  {"id":"other","owned_by":"external","output_modalities":["text"],"supported_features":["tools"]},
  {"id":"filter","owned_by":"nearai","output_modalities":["text"],"supported_features":[]},
  {"id":"paused","owned_by":"nearai","is_ready":false,"output_modalities":["text"],"supported_features":["tools"]}`, 2},
		{"lebrel", "https://api.lebrel.ai/v1/models", `{"id":"lebrel/deepseek-v4.1-flash-uncensored"},{"id":"routed/other"}`, 1},
		{"computecheap", "https://inference.compute.cheap/v1/models", `{"id":"foo-uncensored","name":"Foo"},{"id":"other","available":false}`, 1},
		{"privatemode", "https://api.privatemode.ai/v1/models", `{"id":"glm","tasks":["generate","tool_calling"]},{"id":"emb","tasks":["embed"]}`, 1},
	} {
		t.Run(tc.kind, func(t *testing.T) {
			client := New()
			client.HTTP.Transport = fixedCatalogTransport(func(r *http.Request) (*http.Response, error) {
				if r.URL.String() != tc.endpoint || r.Header.Get("Authorization") != "Bearer fixture" {
					t.Fatal(r.URL)
				}
				return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(`{"data":[` + tc.entries + `]}`))}, nil
			})
			models, err := client.List(t.Context(), domain.Provider{Kind: tc.kind, Credential: "fixture"})
			if err != nil || len(models) != tc.size {
				t.Fatal(models, err)
			}
			variants := 0
			for _, model := range models {
				if strings.Contains(strings.ToLower(model.Name), "uncensored") {
					variants++
				}
			}
			if tc.kind != "privatemode" && variants != 1 {
				t.Fatal(models)
			}
		})
	}
}
