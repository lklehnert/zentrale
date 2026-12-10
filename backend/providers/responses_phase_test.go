package providers

import (
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestIncompleteJSONResponseIsNotACompletedAnswer(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(response http.ResponseWriter, _ *http.Request) {
		_, _ = response.Write([]byte(`{"status":"incomplete","output":[{"type":"message","content":[{"type":"output_text","text":"unfinished"}]}]}`))
	}))
	defer server.Close()

	_, err := New().Complete(
		context.Background(),
		Request{
			Config: domain.Provider{
				Kind:    "openai",
				BaseURL: server.URL,
			},
			Model: domain.LanguageModel{
				ID: "test-model",
			},
		},
	)
	if err == nil || !strings.Contains(err.Error(), "did not complete") {
		t.Fatal("incomplete response was accepted", err)
	}
}
