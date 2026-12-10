package providers

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func TestHealthyStreamCanOutliveTheIdleBudget(t *testing.T) {
	client := New()
	if client.HTTP.Timeout != 0 {
		t.Fatal("a fixed HTTP deadline still interrupts healthy generations")
	}
	client.idleTimeout = 150 * time.Millisecond
	var attempts atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		attempts.Add(1)
		writer.Header().Set("Content-Type", "text/event-stream")
		for range 12 {
			fmt.Fprint(writer, ": keepalive\n\n")
			writer.(http.Flusher).Flush()
			select {
			case <-request.Context().Done():
				return
			case <-time.After(20 * time.Millisecond):
			}
		}
		fmt.Fprint(writer, "data: {\"type\":\"response.completed\",\"response\":{\"output\":[]}}\n\n")
	}))
	defer server.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	_, err := client.Complete(ctx, Request{Config: domain.Provider{Kind: "openai", BaseURL: server.URL}, Model: domain.LanguageModel{ID: "test"}})
	if err != nil || attempts.Load() != 1 {
		t.Fatal(err, attempts.Load())
	}
}

func TestIdleStreamIsClosed(t *testing.T) {
	client := New()
	client.idleTimeout = 50 * time.Millisecond
	server := httptest.NewServer(http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
		writer.Header().Set("Content-Type", "text/event-stream")
		fmt.Fprint(writer, ": keepalive\n\n")
		writer.(http.Flusher).Flush()
		<-request.Context().Done()
	}))
	defer server.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
	defer cancel()
	_, err := client.post(ctx, domain.Provider{BaseURL: server.URL}, "/inference", map[string]any{}, protocolResponses)
	if !errors.Is(err, errProviderIdle) {
		t.Fatal(err)
	}
}

func TestCallerDeadlineNeverStartsAnotherModelRequest(t *testing.T) {
	client, attempts := New(), 0
	client.HTTP.Transport = fixtureTransport(func(request *http.Request) (*http.Response, error) {
		attempts++
		request.Body.Close()
		<-request.Context().Done()
		return nil, request.Context().Err()
	})
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Millisecond)
	defer cancel()
	_, err := client.post(ctx, domain.Provider{BaseURL: "https://provider.example"}, "/inference", map[string]any{}, protocolResponses)
	if !errors.Is(err, context.DeadlineExceeded) || attempts != 1 {
		t.Fatal(err, attempts)
	}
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
