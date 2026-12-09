package huggingface

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/datastore"
)

const testToken = "hf_DummyCredentialForTests123456789"

type roundTripFunc func(*http.Request) (*http.Response, error)

func (run roundTripFunc) RoundTrip(request *http.Request) (*http.Response, error) {
	return run(request)
}

func testService(t *testing.T, run roundTripFunc) *Service {
	t.Helper()
	store, err := datastore.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { store.Close() })

	service := New(store)
	service.Client.Transport = run
	t.Cleanup(service.Close)
	return service
}

func testResponse(request *http.Request, status int, body string) *http.Response {
	return &http.Response{
		StatusCode:    status,
		Header:        make(http.Header),
		Body:          io.NopCloser(strings.NewReader(body)),
		ContentLength: int64(len(body)),
		Request:       request,
	}
}

func TestConnectionValidationSecrecyAndDisconnect(t *testing.T) {
	status := http.StatusOK
	service := testService(t, func(request *http.Request) (*http.Response, error) {
		if request.URL.String() != origin+"/api/whoami-v2" || request.Header.Get("Authorization") != "Bearer "+testToken {
			t.Fatal("unexpected credential request", request.URL)
		}

		body := `{"type":"user","name":"dataset-user","auth":{"accessToken":"` + testToken + `"}}`
		return testResponse(request, status, body), nil
	})

	for _, invalid := range []string{"", "token", "hf_with\naHeader", "hf_" + strings.Repeat("x", 513)} {
		if _, err := service.Connect(context.Background(), invalid); err == nil {
			t.Fatal("invalid token accepted")
		}
	}

	connection, err := service.Connect(context.Background(), " "+testToken+" ")
	if err != nil || !connection.Connected || connection.UserName != "dataset-user" || connection.CheckedAt.IsZero() {
		t.Fatal("connect failed", connection, err)
	}

	encoded, _ := json.Marshal(connection)
	if strings.Contains(string(encoded), testToken) {
		t.Fatal("connection exposed a credential")
	}

	status = http.StatusUnauthorized
	if _, err := service.Connect(context.Background(), testToken); err == nil || strings.Contains(err.Error(), testToken) {
		t.Fatal("authentication failure was not sanitized", err)
	}

	current, err := service.Status()
	if err != nil || current != connection {
		t.Fatal("failed login replaced the old connection", current, err)
	}

	if err := service.Disconnect(); err != nil {
		t.Fatal(err)
	}

	current, err = service.Status()
	if err != nil || current.Connected || current.UserName != "" {
		t.Fatal("disconnect retained account state", current, err)
	}
}

func TestDisconnectInvalidatesInFlightLogin(t *testing.T) {
	started := make(chan struct{})
	proceed := make(chan struct{})
	service := testService(t, func(request *http.Request) (*http.Response, error) {
		close(started)
		<-proceed // Simulate a transport which returns even after cancellation.
		return testResponse(request, 200, `{"type":"user","name":"old-login"}`), nil
	})

	done := make(chan error, 1)
	go func() {
		_, err := service.Connect(context.Background(), testToken)
		done <- err
	}()
	<-started

	if err := service.Disconnect(); err != nil {
		close(proceed)
		t.Fatal(err)
	}
	close(proceed)

	select {
	case err := <-done:
		if err == nil {
			t.Fatal("an old login resurrected a disconnected account")
		}
	case <-time.After(3 * time.Second):
		t.Fatal("login did not finish after cancellation")
	}

	current, err := service.Status()
	if err != nil || current.Connected {
		t.Fatal("connection resurrected", current, err)
	}
}

func TestRedirectsStripCredentialsAndRejectOtherOrigins(t *testing.T) {
	seenCDN := false
	service := testService(t, func(request *http.Request) (*http.Response, error) {
		if request.URL.Host == "huggingface.co" {
			if request.Header.Get("Authorization") != "Bearer "+testToken {
				t.Fatal("initial authorization missing")
			}

			response := testResponse(request, 302, "")
			response.Header.Set("Location", "https://cdn-lfs.huggingface.co/object?signature=private-signed-value")
			return response, nil
		}

		seenCDN = true
		if request.Header.Get("Authorization") != "" || request.Header.Get("Cookie") != "" {
			t.Fatal("credential forwarded to CDN")
		}

		return testResponse(request, 200, "content"), nil
	})

	response, err := service.getIdentity(t.Context(), testToken)
	if err != nil || !seenCDN {
		t.Fatal("approved CDN redirect failed", err)
	}
	response.Body.Close()

	for _, address := range []string{
		"http://huggingface.co/file", "https://huggingface.co.evil.invalid/file",
		"https://127.0.0.1/file", "https://user@hf.co/file", "https://hf.co:8443/file",
	} {
		request, _ := http.NewRequest("GET", address, nil)
		if err := checkRedirect(request, nil); err == nil {
			t.Fatal("unsafe redirect accepted", address)
		}
	}

	request, _ := http.NewRequest("GET", "https://hf.co/file", nil)
	if err := checkRedirect(request, make([]*http.Request, 6)); err == nil {
		t.Fatal("unbounded redirects accepted")
	}
}

func TestIdentityFailuresNeverExposeSecrets(t *testing.T) {
	for _, status := range []int{401, 403, 404, 429, 500} {
		t.Run(http.StatusText(status), func(t *testing.T) {
			service := testService(t, func(request *http.Request) (*http.Response, error) {
				return testResponse(request, status, `{"error":"`+testToken+` private server response"}`), nil
			})

			_, err := service.Connect(t.Context(), testToken)
			if err == nil || strings.Contains(err.Error(), testToken) || strings.Contains(err.Error(), "UNAUTHENTICATED") {
				t.Fatal("unsafe identity error", err)
			}
		})
	}

	service := testService(t, func(request *http.Request) (*http.Response, error) {
		return nil, errors.New("https://cdn-lfs.hf.co/object?signature=" + testToken)
	})
	_, err := service.Connect(t.Context(), testToken)
	if err == nil || strings.Contains(err.Error(), testToken) || strings.Contains(err.Error(), "signature") {
		t.Fatal("transport URL leaked", err)
	}
}

func TestClosedServiceRejectsNewRequestsWithoutDeletingCredentials(t *testing.T) {
	service := testService(t, func(request *http.Request) (*http.Response, error) {
		return testResponse(request, 200, `{"type":"user","name":"retained-account"}`), nil
	})
	if _, err := service.Connect(context.Background(), testToken); err != nil {
		t.Fatal(err)
	}

	service.Close()
	if _, err := service.RewriteInSpace(t.Context(), "https://team-writer.hf.space", "rewrite", "text", "retained-account"); err == nil {
		t.Fatal("shutdown allowed a Space prediction")
	}

	if _, err := service.Connect(context.Background(), testToken); err == nil {
		t.Fatal("shutdown allowed a new login")
	}

	connection, err := service.Status()
	if err != nil || !connection.Connected || connection.UserName != "retained-account" {
		t.Fatal("shutdown deleted a saved connection", connection, err)
	}
}
