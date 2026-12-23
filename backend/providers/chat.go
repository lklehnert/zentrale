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

func (client *HTTPClient) chat(ctx context.Context, request Request) (Result, error) {
	messages := textMessages(request.Messages)
	if request.System != "" {
		messages = append([]any{map[string]any{"role": "system", "content": request.System}}, messages...)
	}

	body := map[string]any{"model": request.Model.ID, "messages": messages}
	if len(request.StopSequences) > 0 {
		body["stop"] = request.StopSequences
	}
	if request.MaxOutputTokens > 0 {
		key := "max_tokens"
		if request.Config.Kind == "featherless" {
			key = "max_completion_tokens"
		}
		body[key] = request.MaxOutputTokens
	}

	applyReasoning(body, request, protocolChatCompletions)
	data, err := client.ChatCompletion(ctx, request.Config, body)
	if err != nil {
		return Result{}, err
	}

	choices := asArray(data["choices"])
	if len(choices) == 0 {
		return Result{}, errors.New("provider returned no choices")
	}

	choice := asObject(choices[0])
	message := asObject(choice["message"])
	result := Result{Text: chatVisibleText(message["content"])}
	result.Truncated = choice["finish_reason"] == "length"
	result.Refused = choice["finish_reason"] == "content_filter" || asString(message["refusal"]) != ""
	if result.Text == "" {
		result.Text = asString(message["refusal"])
	}

	result.UnexpectedToolCall = len(asArray(message["tool_calls"])) > 0 || message["function_call"] != nil || choice["finish_reason"] == "tool_calls" || choice["finish_reason"] == "function_call"
	readUsage(&result, data, protocolChatCompletions)

	return result, nil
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
