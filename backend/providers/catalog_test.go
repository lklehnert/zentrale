package providers

import (
	"context"
	"fmt"
	"math"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestCommandCodeCatalogChoosesSupportedInferenceEndpoint(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/inference/v1/models" || r.Header.Get("Authorization") != "Bearer key" {
			t.Error("incorrect MOAT catalog request", r.URL.Path)
		}
		_, _ = w.Write([]byte(`{"data":[
			{"id":"claude-example","context_length":1000000,"supported_endpoints":["/messages"]},
			{"id":"deepseek/example","supported_endpoints":["/chat/completions","/messages","/responses"]},
			{"id":"decision-only","supported_endpoints":["/systemone"]}
		]}`))
	}))
	defer server.Close()

	models, err := New().List(t.Context(), domain.Provider{ID: "moat", Kind: "commandcode", BaseURL: server.URL + "/inference/v1", Credential: "key"})
	if err != nil || len(models) != 2 || models[0].InferenceEndpoint != "/messages" || models[0].ContextWindow != 1000000 || models[1].InferenceEndpoint != "/chat/completions" {
		t.Fatalf("unexpected MOAT catalog: %+v, %v", models, err)
	}
}

func TestFeatherlessCatalogIncludesModelsBeyondTheFirstPage(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		if request.URL.Path != "/models" || request.URL.Query().Get("per_page") != "1000" ||
			request.Header.Get("Authorization") != "Bearer key" {
			t.Errorf("unexpected Featherless catalog request: %s", request.URL)
		}
		switch request.URL.Query().Get("page") {
		case "1":
			_, _ = writer.Write([]byte(`{"data":[{"id":"team/model"},{"id":"team/unavailable","available_on_current_plan":false}],"pagination":{"current_page":1,"total_pages":2}}`))
		case "2":
			_, _ = writer.Write([]byte(`{"data":[{"id":"abacusai/Smaug-Humanizer","context_length":32768,"pricing":{"prompt":"0.0000012","completion":"0.0000048"}}],"pagination":{"current_page":2,"total_pages":2}}`))
		default:
			t.Errorf("unexpected Featherless page: %s", request.URL)
		}
	}))
	defer server.Close()
	models, err := New().List(context.Background(), domain.Provider{ID: "account", Kind: "featherless", BaseURL: server.URL, Credential: "key"})
	if err != nil || len(models) != 2 || models[0].ID != "abacusai/Smaug-Humanizer" || !models[0].PricesKnown {
		t.Fatalf("models = %+v, error = %v", models, err)
	}
}

func TestCatalogPaginationAuthenticationAndGenerationFilter(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		if request.Header.Get("x-goog-api-key") != "secret" {
			t.Error("missing account credential")
		}

		if request.URL.Query().Get("pageToken") == "next page" {
			_, _ = writer.Write([]byte(`{"models":[{"name":"models/chat-two","displayName":"Second model","inputTokenLimit":100000,"supportedGenerationMethods":["generateContent"]}]}`))
		} else {
			_, _ = writer.Write([]byte(`{"models":[{"name":"models/embedding","supportedGenerationMethods":["embedContent"]},{"name":"models/chat-one","displayName":"First model","inputTokenLimit":32000,"supportedGenerationMethods":["generateContent"]}],"nextPageToken":"next page"}`))
		}
	}))
	defer server.Close()

	models, err := New().List(
		context.Background(),
		domain.Provider{
			ID:         "account",
			Kind:       "gemini",
			BaseURL:    server.URL,
			Credential: "secret",
		},
	)
	if err != nil {
		t.Fatal(err)
	}

	if len(models) != 2 || models[0].ID != "chat-one" || models[1].ContextWindow != 100000 {
		t.Fatalf("models: %+v", models)
	}
}

func TestNativeAccountCatalogAndPrices(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		if request.Header.Get("Authorization") != "Bearer access" ||
			request.Header.Get("ChatGPT-Account-Id") != "account-one" {
			t.Error("native account headers missing")
		}

		if request.URL.Query().Get("client_version") == "" {
			t.Error("missing native catalog version")
		}

		_, _ = writer.Write([]byte(`{"models":[{"slug":"native-model","display_name":"Native Model","context_window":128000},{"slug":"hidden","visibility":"hidden"}]}`))
	}))
	defer server.Close()

	models, err := New().List(
		context.Background(),
		domain.Provider{
			ID:       "account",
			Kind:     "openai",
			AuthMode: "device",
			BaseURL:  server.URL,
			OAuth: &domain.OAuthTokens{
				AccessToken: "access",
				AccountID:   "account-one",
			},
		},
	)
	if err != nil || len(models) != 1 || models[0].ID != "native-model" {
		t.Fatalf("native models: %+v %v", models, err)
	}

	priced, include := decodeModel(
		domain.Provider{
			ID: "account",
		},
		map[string]any{
			"id":             "priced",
			"context_length": float64(128000),
			"pricing": map[string]any{
				"prompt":           "0.000002",
				"completion":       "0.00001",
				"input_cache_read": "0.0000002",
			},
		},
	)
	if !include ||
		!priced.PricesKnown ||
		priced.InputPrice != 2 ||
		priced.OutputPrice != 10 ||
		math.Abs(priced.CachedPrice-0.2) > 1e-10 {
		t.Fatalf("token prices: %+v", priced)
	}

	unknown, _ := decodeModel(domain.Provider{}, map[string]any{"id": "unknown"})
	if unknown.PricesKnown || !unknown.MetadataEstimated {
		t.Fatal("missing metadata presented as known")
	}
}

func TestDynamicAndInvalidPricesRemainUnknown(t *testing.T) {
	for _, value := range []string{"-1", "dynamic", "NaN", "+Inf", "1e300"} {
		model, _ := decodeModel(
			domain.Provider{},
			map[string]any{
				"id": "router",
				"pricing": map[string]any{
					"prompt":     value,
					"completion": "0",
				},
			},
		)
		if model.PricesKnown || model.InputPrice != 0 {
			t.Fatalf("invalid price %q became a cost: %+v", value, model)
		}
	}
}

func TestCatalogCannotForwardCredentialsOrFollowProviderURLs(t *testing.T) {
	other := httptest.NewServer(http.HandlerFunc(func(http.ResponseWriter, *http.Request) {
		t.Error("unexpected follow-up request")
	}))
	defer other.Close()
	type args struct {
		name     string
		redirect bool
	}
	for _, test := range []args{{"redirect", true}, {"repeated opaque cursor", false}} {
		t.Run(test.name, func(t *testing.T) {
			var calls atomic.Int32
			s := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				n := calls.Add(1)
				if r.URL.Path != "/models" || r.Header.Get("x-api-key") != "test-key" || r.Header.Get("anthropic-version") != "2023-06-01" {
					t.Error("wrong account headers", r.URL)
				}
				if test.redirect {
					http.Redirect(w, r, other.URL, http.StatusFound)
					return
				}
				cursor := other.URL + "/models?more=1&after_id=bad"
				if n > 1 && (r.URL.Query().Get("after_id") != cursor || len(r.URL.Query()) != 2) {
					t.Error("cursor changed request", r.URL)
				}
				fmt.Fprintf(w, `{"has_more":true,"last_id":%q,"data":[{"id":"model"}]}`, cursor)
			}))
			defer s.Close()
			models, err := New().List(t.Context(), domain.Provider{BaseURL: s.URL, Kind: "anthropic", Credential: "test-key"})
			if err == nil || len(models) != 0 || calls.Load() > 2 || (!test.redirect && calls.Load() != 2) {
				t.Fatal("incomplete account list accepted", models, err, calls.Load())
			}
		})
	}
}
