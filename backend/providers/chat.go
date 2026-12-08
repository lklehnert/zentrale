package providers

import (
	"context"
	"errors"
	"strings"
)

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
	var hints map[string]any
	if reusablePrompt(request) {
		switch request.Config.Kind {
		case "mistral":
			hints = map[string]any{"prompt_cache_key": request.CacheKey}
		case "openrouter":
			hints = map[string]any{"session_id": request.CacheKey}
			if strings.HasPrefix(strings.TrimPrefix(request.Model.ID, "~"), "anthropic/") {
				hints["cache_control"] = ephemeralCache()
			}
		}
	}
	data, err := client.postWithCacheHints(ctx, request, protocolChatCompletions, "/chat/completions", body, hints)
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
