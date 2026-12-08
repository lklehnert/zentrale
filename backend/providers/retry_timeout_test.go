package providers

import (
	"context"
	"errors"
	"io"
	"net/http"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

type timeoutBody struct{ prefix io.Reader }

func (body *timeoutBody) Read(value []byte) (int, error) {
	if body.prefix != nil {
		n, err := body.prefix.Read(value)
		if n > 0 {
			return n, nil
		}
		if err != io.EOF {
			return n, err
		}
		body.prefix = nil
	}
	return 0, context.DeadlineExceeded
}
func (*timeoutBody) Close() error { return nil }

func TestProviderRetriesAttemptTimeoutsButNotCallerCancellation(t *testing.T) {
	for _, phase := range []string{"transport", "body", "stream"} {
		t.Run(phase, func(t *testing.T) {
			client, attempts := New(), 0
			var waits []time.Duration
			client.waitRetry = func(_ context.Context, delay time.Duration) error { waits = append(waits, delay); return nil }
			client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
				attempts++
				_ = request.Body.Close()
				if attempts == 3 {
					return fixtureResponse(200, `{"ok":true}`), nil
				}
				if phase == "transport" {
					return nil, context.DeadlineExceeded
				}
				response := fixtureResponse(200, "")
				response.Body = &timeoutBody{}
				if phase == "stream" {
					response.Header.Set("Content-Type", "text/event-stream")
				}
				return response, nil
			})
			result, err := client.post(context.Background(), domain.Provider{BaseURL: "https://provider.example"}, "/inference", map[string]any{}, streamRequest{})
			if err != nil || result["ok"] != true || attempts != 3 || len(waits) != 2 || waits[1] <= waits[0] {
				t.Fatal(result, err, attempts, waits)
			}
		})
	}
	ctx, cancel := context.WithCancel(context.Background())
	client := New()
	client.waitRetry = func(context.Context, time.Duration) error { t.Fatal("retry after cancellation"); return nil }
	client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
		_ = request.Body.Close()
		cancel()
		return nil, context.DeadlineExceeded
	})
	_, err := client.post(ctx, domain.Provider{BaseURL: "https://provider.example"}, "/inference", map[string]any{}, streamRequest{})
	if !errors.Is(err, context.Canceled) {
		t.Fatal(err)
	}
}
