package providers

import (
	"encoding/json"
	"io"
	"net/http"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

type privacyTransport func(*http.Request) (*http.Response, error)

func (run privacyTransport) RoundTrip(r *http.Request) (*http.Response, error) { return run(r) }

func TestFixedChatProviders(t *testing.T) {
	for _, kind := range []string{"redpill", "lebrel", "nearai", "privatemode", "computecheap"} {
		for _, billing := range []string{"metered", "fixed"} {
			p := domain.Provider{Kind: kind, OwnerID: "user", BillingMode: billing}
			if err := Validate(&p); err != nil || p.AuthMode != "api" || p.BaseURL == "" {
				t.Fatal(p, err)
			}
			if kind != "computecheap" {
				other := domain.Provider{Kind: "litellm", BaseURL: p.BaseURL}
				if Validate(&other) == nil {
					t.Errorf("%s accepts plain transport", kind)
				}
			}
			p.BaseURL = "https://different.example/v1"
			if Validate(&p) == nil {
				t.Errorf("%s accepted a custom URL", kind)
			}
		}
	}
}

func TestNoPlaintextFallback(t *testing.T) {
	t.Setenv("ZENTRALE_INFERENCE_DIR", t.TempDir())
	client := New()
	client.HTTP.Transport = privacyTransport(func(*http.Request) (*http.Response, error) {
		t.Fatal("ordinary HTTP transport used for encrypted inference")
		return nil, nil
	})
	for _, kind := range []string{"redpill", "lebrel", "nearai", "privatemode"} {
		_, err := client.Complete(t.Context(), Request{Config: domain.Provider{Kind: kind, Credential: "sensitive-key"}, Model: domain.LanguageModel{ID: "model"}, System: "private content"})
		if err == nil || strings.Contains(err.Error(), "sensitive-key") || strings.Contains(err.Error(), "private content") {
			t.Fatal(kind, err)
		}
	}
}

func TestSDKOnlyAcceptsPreviewFramesBeforeFinalReply(t *testing.T) {
	const preview = "{\"preview\":\"Hi\\n\"}\n"
	const reply = `{"status":200,"result":{"choices":[]}}`
	var received string
	appendText := func(text string) { received += text }
	data, err := readSDKReply(strings.NewReader(preview+reply), 128, appendText)
	if err != nil || string(data) != reply || received != "Hi\n" {
		t.Fatal(string(data), received, err)
	}
	for _, invalid := range []string{preview, preview + reply + "\n" + reply, strings.Repeat(preview, 9) + reply, "malformed\n" + reply} {
		if _, err := readSDKReply(strings.NewReader(invalid), 128, appendText); err == nil {
			t.Fatal("accepted invalid framing")
		}
	}
}

func TestProviderRequestPrivacy(t *testing.T) {
	for _, kind := range []string{"openrouter", "commandcode", "litellm", "computecheap"} {
		t.Run(kind, func(t *testing.T) {
			client := New()
			calls := 0
			client.HTTP.Transport = privacyTransport(func(r *http.Request) (*http.Response, error) {
				calls++
				var body map[string]any
				if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
					t.Fatal(err)
				}
				switch kind {
				case "openrouter":
					if asObject(body["provider"])["zdr"] != true || body["store"] != false {
						t.Fatal(body)
					}
				case "commandcode":
					if r.Header.Get("X-Cmd-Zdr") != "1" {
						t.Fatal("missing ZDR")
					}
				case "litellm":
					if body["no-log"] != true || r.Header.Get("X-Litellm-Enable-Message-Redaction") != "true" {
						t.Fatal(body)
					}
				case "computecheap":
					if r.URL.String() != "https://inference.compute.cheap/v1/chat/completions" || body["model"] != "model-uncensored" || body["provider"] != nil || r.Header.Get("Authorization") != "Bearer key" {
						t.Fatal(r.URL, body)
					}
				}
				return &http.Response{StatusCode: 200, Header: http.Header{"Content-Type": []string{"application/json"}}, Body: io.NopCloser(strings.NewReader(`{"choices":[{"message":{"content":"ok"}}]}`))}, nil
			})
			p := domain.Provider{Kind: kind, Credential: "key"}
			if kind == "litellm" {
				p.BaseURL = "https://example.com/v1"
			}
			result, err := client.Complete(t.Context(), Request{Config: p, Model: domain.LanguageModel{ID: "model-uncensored", InferenceEndpoint: "/chat/completions"}, System: "test"})
			if err != nil || result.Text != "ok" || calls != 1 {
				t.Fatal(result, err, calls)
			}
		})
	}
}
