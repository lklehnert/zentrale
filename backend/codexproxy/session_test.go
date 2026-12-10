package codexproxy

import (
	"fmt"
	"strings"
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
		_, config, err := session.configuration(t.Context(), "", "")
		if err != nil || !strings.Contains(config, fmt.Sprintf("supports_websockets = %t\n", test.websocket)) {
			t.Errorf("%s (%s): expected websocket=%t, error=%v", test.endpoint, test.setting, test.websocket, err)
		}
	}
}
