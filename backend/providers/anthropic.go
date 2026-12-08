package providers

import (
	"context"
)

func (client *HTTPClient) anthropic(ctx context.Context, request Request) (Result, error) {
	messages := textMessages(request.Messages)
	body := map[string]any{"model": request.Model.ID, "max_tokens": 8192, "messages": messages}
	if request.System != "" {
		system := map[string]any{"type": "text", "text": request.System}
		if request.Config.PromptCacheMode != "off" {
			system["cache_control"] = ephemeralCache()
		}
		body["system"] = []any{system}
	}
	if request.MaxOutputTokens > 0 {
		body["max_tokens"] = request.MaxOutputTokens
	}

	applyReasoning(body, request, protocolMessages)
	var hints map[string]any
	if reusablePrompt(request) && len(messages) > 0 {
		hints = map[string]any{"cache_control": ephemeralCache()}
	}
	data, err := client.postWithCacheHints(ctx, request, protocolMessages, "/messages", body, hints)
	if err != nil {
		return Result{}, err
	}

	result := Result{
		Truncated:          data["stop_reason"] == "max_tokens",
		Refused:            data["stop_reason"] == "refusal",
		UnexpectedToolCall: data["stop_reason"] == "tool_use",
	}

	for _, item := range asArray(data["content"]) {
		item := asObject(item)

		switch asString(item["type"]) {
		case "text":
			result.Text += asString(item["text"])
		case "tool_use", "server_tool_use":
			result.UnexpectedToolCall = true
		}
	}

	readUsage(&result, data, protocolMessages)

	return result, nil
}
