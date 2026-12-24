package providers

import (
	"encoding/json"
	"github.com/lklehnert/zentrale/domain"
	"testing"
)

func TestReasoningPayloads(t *testing.T) {
	for _, tc := range []struct {
		kind, model, effort string
		protocol            inferenceProtocol
		key                 string
		want                any
	}{
		{"openai", "gpt-5.4", "xhigh", protocolResponses, "reasoning", map[string]any{"effort": "xhigh"}},
		{"litellm", "o3", "xhigh", protocolChatCompletions, "reasoning_effort", "high"},
		{"litellm", "custom-reasoner", "xhigh", protocolChatCompletions, "reasoning_effort", "xhigh"},
		{"mistral", "custom-reasoner", "high", protocolChatCompletions, "reasoning_effort", "high"},
		{"openai", "custom-reasoner", "high", protocolResponses, "reasoning", map[string]any{"effort": "high"}},
		{"openrouter", "custom/reasoner", "medium", protocolChatCompletions, "reasoning", map[string]any{"effort": "medium"}},
		{"anthropic", "custom-reasoner", "xhigh", protocolMessages, "thinking", map[string]any{"type": "enabled", "budget_tokens": 6144}},
		{"gemini", "custom-reasoner", "xhigh", protocolGenerateContent, "generationConfig", map[string]any{"thinkingConfig": map[string]any{"thinkingBudget": 24576}}},
		{"openrouter", "openai/gpt-5.4", "medium", protocolChatCompletions, "reasoning", map[string]any{"effort": "medium"}},
		{"anthropic", "claude-sonnet-4-6", "medium", protocolMessages, "output_config", map[string]any{"effort": "medium"}},
		{"anthropic", "claude-sonnet-4-5", "high", protocolMessages, "thinking", map[string]any{"type": "enabled", "budget_tokens": 6144}},
		{"gemini", "gemini-3-flash-preview", "medium", protocolGenerateContent, "generationConfig", map[string]any{"thinkingConfig": map[string]any{"thinkingLevel": "medium"}}},
		{"gemini", "gemini-2.5-pro", "high", protocolGenerateContent, "generationConfig", map[string]any{"thinkingConfig": map[string]any{"thinkingBudget": 24576}}},
	} {
		t.Run(tc.kind+"/"+tc.model, func(t *testing.T) {
			body, err := tc.protocol.body(Request{Config: domain.Provider{Kind: tc.kind}, Model: domain.LanguageModel{ID: tc.model}, ReasoningLevel: tc.effort})
			if err != nil {
				t.Fatal(err)
			}
			got, _ := json.Marshal(body[tc.key])
			want, _ := json.Marshal(tc.want)
			if string(got) != string(want) {
				t.Fatalf("payload = %#v, want %#v", body, tc.want)
			}
		})
	}
}

func TestReasoningOmittedForDefault(t *testing.T) {
	for _, tc := range []struct{ model, effort string }{{"custom-reasoner", ""}, {"custom-reasoner", "default"}, {"gpt-5.4", "default"}, {"gpt-5.4", ""}} {
		for _, protocol := range []inferenceProtocol{protocolResponses, protocolChatCompletions, protocolMessages, protocolGenerateContent} {
			body, err := protocol.body(Request{Config: domain.Provider{Kind: "openai"}, Model: domain.LanguageModel{ID: tc.model}, ReasoningLevel: tc.effort})
			if err != nil {
				t.Fatal(err)
			}
			if body["reasoning"] != nil || body["reasoning_effort"] != nil || body["thinking"] != nil || body["output_config"] != nil || body["generationConfig"] != nil {
				t.Fatalf("unexpected reasoning parameters: %#v", body)
			}
		}
	}
}
