package providers

import (
	"context"
	"errors"
	"io"
	"net/http"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func TestProviderRetriesTemporaryRejectionsWithIdenticalRequest(t *testing.T) {
	for _, kind := range []string{
		"openai",
		"anthropic",
		"gemini",
		"mistral",
		"openrouter",
		"opencode",
		"litellm",
	} {
		t.Run(kind, func(t *testing.T) {
			client := New()
			attempts, waits := 0, 0
			client.waitRetry = func(context.Context, time.Duration) error {
				waits++
				return nil
			}

			var original string
			client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
				attempts++
				body, _ := io.ReadAll(request.Body)
				_ = request.Body.Close()

				if attempts == 1 {
					original = string(body)
				}

				if string(body) != original ||
					!strings.Contains(string(body), "stable-cache-key") ||
					request.Header.Get("Content-Type") != "application/json" {
					t.Fatal("request changed across retry")
				}

				credential := request.Header.Get("Authorization") + request.Header.Get("x-api-key") + request.Header.Get("x-goog-api-key")
				if !strings.Contains(credential, "test-credential") {
					t.Fatal("authentication lost")
				}

				if attempts < 3 {
					return fixtureResponse(503, `{"error":{"code":"overloaded"}}`), nil
				}

				return fixtureResponse(200, `{"ok":true}`), nil
			})

			result, err := client.post(
				context.Background(),
				domain.Provider{
					Kind:       kind,
					BaseURL:    "https://provider.example/v1",
					Credential: "test-credential",
				},
				"/inference",
				map[string]any{
					"prompt_cache_key": "stable-cache-key",
				},
				streamRequest{},
			)
			if err != nil || result["ok"] != true || attempts != 3 || waits != 2 {
				t.Fatal(result, err, attempts, waits)
			}
		})
	}
}

func TestProviderDoesNotRetryPermanentFailures(t *testing.T) {
	for _, fixture := range []struct {
		name         string
		status       int
		body, advice string
	}{
		{"invalid credentials", 401, `{}`, ""},
		{"invalid model", 400, `{}`, ""},
		{"billing quota", 429, `{"error":{"code":"insufficient_quota"}}`, ""},
		{"anthropic billing", 429, `{"error":{"type":"credit_balance_too_low"}}`, ""},
		{"long server backoff", 429, `{}`, "3600"},
		{"malformed response", 200, `invalid`, ""},
	} {
		t.Run(fixture.name, func(t *testing.T) {
			client, attempts := New(), 0
			client.waitRetry = func(context.Context, time.Duration) error {
				t.Fatal("unexpected retry")
				return nil
			}

			client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
				attempts++
				_ = request.Body.Close()

				response := fixtureResponse(fixture.status, fixture.body)
				response.Header.Set("Retry-After", fixture.advice)

				return response, nil
			})

			_, err := client.post(
				context.Background(),
				domain.Provider{
					BaseURL: "https://provider.example",
				},
				"/inference",
				map[string]any{}, streamRequest{},
			)
			if err == nil || attempts != 1 {
				t.Fatal(err, attempts)
			}
		})
	}
}

func TestCyberPolicyRequestIsNotRetried(t *testing.T) {
	for _, test := range []struct {
		name   string
		status int
		body   string
	}{
		{"HTTP", 503, `{"error":{"code":"cyber_policy"}}`},
		{"stream", 200, "data: " + `{"type":"response.failed","response":{"error":{"code":"cyber_policy","message":"Content flagged"}}}` + "\n\n"},
	} {
		t.Run(test.name, func(t *testing.T) {
			client := New()
			attempts := 0
			client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
				attempts++
				_ = request.Body.Close()
				return fixtureResponse(test.status, test.body), nil
			})
			client.waitRetry = func(context.Context, time.Duration) error {
				t.Fatal("policy rejection scheduled a retry")
				return nil
			}

			_, err := client.Complete(context.Background(), Request{
				Config: domain.Provider{Kind: "openai", BaseURL: "https://provider.example"},
				Model:  domain.LanguageModel{ID: "test"},
			})
			if !IsCyberPolicyError(err) || attempts != 1 {
				t.Fatal(err, attempts)
			}
		})
	}
}

func TestProviderRetryLimitAdviceAndCancellation(t *testing.T) {
	client, attempts, waits := New(), 0, 0
	client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
		attempts++
		_ = request.Body.Close()
		response := fixtureResponse(429, `{}`)
		response.Header.Set("Retry-After", "2")

		return response, nil
	})

	client.waitRetry = func(_ context.Context, delay time.Duration) error {
		waits++

		if delay < time.Second || delay > 2*time.Second {
			t.Fatal("Retry-After ignored", delay)
		}

		return nil
	}

	_, err := client.post(
		context.Background(),
		domain.Provider{
			BaseURL: "https://provider.example",
		},
		"/inference",
		map[string]any{}, streamRequest{},
	)
	if err == nil || attempts != providerAttempts || waits != providerAttempts-1 {
		t.Fatal(err, attempts, waits)
	}

	ctx, cancel := context.WithCancel(context.Background())
	attempts = 0
	client.waitRetry = func(ctx context.Context, delay time.Duration) error {
		cancel()
		return waitForProviderRetry(ctx, delay)
	}

	_, err = client.post(ctx, domain.Provider{
		BaseURL: "https://provider.example",
	}, "/inference", map[string]any{}, streamRequest{})
	if !errors.Is(err, context.Canceled) || attempts != 1 {
		t.Fatal(err, attempts)
	}

	now := time.Now().UTC().Truncate(time.Second)
	if delay, ok := providerRetryAfter(now.Add(5*time.Second).Format(http.TimeFormat), now); !ok ||
		delay != 5*time.Second {
		t.Fatal(delay, ok)
	}
}

func TestProvider503BackoffGrowsAndExhaustionKeepsHTTPError(t *testing.T) {
	client := New()
	attempts := 0
	waits := []time.Duration{}
	client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
		attempts++
		_ = request.Body.Close()
		return fixtureResponse(503, `{}`), nil
	})
	client.waitRetry = func(_ context.Context, delay time.Duration) error {
		waits = append(waits, delay)
		return nil
	}
	_, err := client.post(context.Background(), domain.Provider{BaseURL: "https://provider.example"}, "/inference", map[string]any{}, streamRequest{})
	var failure *HTTPError
	if !errors.As(err, &failure) || failure.Status != 503 || attempts != 4 || len(waits) != 3 {
		t.Fatal(err, attempts, waits)
	}
	for index, delay := range waits {
		base := time.Second * (1 << index)
		if delay < base*9/10 || delay > base*11/10 || (index > 0 && delay <= waits[index-1]) {
			t.Fatal("expected growing 1/2/4-second backoff with jitter", waits)
		}
	}
}

func TestSlowGenerationDoesNotConsumeTheRetryBackoffBudget(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		client, attempts := New(), 0
		client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
			attempts++
			request.Body.Close()
			if attempts == 1 {
				time.Sleep(time.Minute)
				return fixtureResponse(503, `{}`), nil
			}
			return fixtureResponse(200, `{"ok":true}`), nil
		})
		result, err := client.post(context.Background(), domain.Provider{BaseURL: "https://provider.example"}, "/inference", map[string]any{}, streamRequest{})
		if err != nil || result["ok"] != true || attempts != 2 {
			t.Fatal("a slow first attempt prevented recovery", result, err, attempts)
		}
	})
}

type fixtureTransport func(*http.Request) (*http.Response, error)

func (transport fixtureTransport) RoundTrip(request *http.Request) (*http.Response, error) {
	return transport(request)
}

func fixtureResponse(status int, body string) *http.Response {
	return &http.Response{
		StatusCode: status,
		Header: http.Header{
			"Content-Type": []string{
				"application/json",
			},
		},
		Body: io.NopCloser(strings.NewReader(body)),
	}
}
