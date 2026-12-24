package providers

import (
	"context"
	"errors"

	"github.com/lklehnert/zentrale/domain"
)

type chatPreviewKey struct{}

// WithChatPreview requests transient assistant text from the authenticated
// RedPill stream. Never use these fragments as model input or as a result.
func WithChatPreview(ctx context.Context, appendText func(string)) context.Context {
	return context.WithValue(ctx, chatPreviewKey{}, appendText)
}

func chatPreview(ctx context.Context, kind string) func(string) {
	if kind != "redpill" {
		return nil
	}
	appendText, _ := ctx.Value(chatPreviewKey{}).(func(string))
	return appendText
}

// ChatCompletion is shared by the local Responses bridge and auxiliary inference.
func (client *HTTPClient) ChatCompletion(ctx context.Context, config domain.Provider, body map[string]any) (map[string]any, error) {
	if err := Validate(&config); err != nil {
		return nil, err
	}
	if UsesChatBridge(config.Kind) {
		if config.Credential == "" || asString(body["model"]) == "" {
			return nil, errors.New("an API key and a model are required")
		}
		body["stream"] = chatPreview(ctx, config.Kind) != nil
		if config.Kind == "lebrel" && body["reasoning_effort"] != nil {
			delete(body, "reasoning_effort")
			body["thinking"] = true
		}
	}
	data, err := client.post(ctx, config, "/chat/completions", body, protocolChatCompletions)
	return data, sanitizeResponseFailure(err, config)
}
