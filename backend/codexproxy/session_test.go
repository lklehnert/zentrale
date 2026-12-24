package codexproxy

import (
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestCodexOwnsResponsesTransport(t *testing.T) {
	for _, test := range []struct {
		endpoint, setting string
		websocket         bool
	}{
		{"https://api.openai.com/v1", "", true},
		{"https://api.openai.com/v1", "http", false},
		{"https://gateway.example/v1", "auto", false},
		{"https://gateway.example/v1", "websocket", true},
	} {
		session := Session{
			Provider: domain.Provider{Kind: "openai", BaseURL: test.endpoint, ResponsesTransport: test.setting},
			Model:    domain.LanguageModel{ID: "test"},
		}

		if session.websocket() != test.websocket {
			t.Errorf("%s (%s): expected websocket=%t", test.endpoint, test.setting, test.websocket)
		}
	}
}
