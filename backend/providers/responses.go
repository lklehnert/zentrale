package providers

import (
	"context"
)

func (client *HTTPClient) responses(ctx context.Context, request Request) (Result, error) {
	body := map[string]any{
		"model":            request.Model.ID,
		"instructions":     request.System,
		"input":            textMessages(request.Messages),
		"tools":            []any{},
		"prompt_cache_key": request.CacheKey,
		"store":            false,
	}
	if request.MaxOutputTokens > 0 {
		body["max_output_tokens"] = request.MaxOutputTokens
	}

	if request.Config.AuthMode == "device" {
		body["stream"] = true
	}

	applyReasoning(body, request, protocolResponses)
	unmarked := body
	if !request.SingleAttempt && client.useResponsesBreakpoints(request) {
		body = withResponsesBreakpoints(body)
	}
	data, err := client.responsesTransport(ctx, request, body)
	if err != nil && body["prompt_cache_options"] != nil && rejectedCacheOption(err) {
		client.disableFeature(request, "cache")
		data, err = client.responsesTransport(ctx, request, unmarked)
	}
	if err != nil {
		return Result{}, err
	}

	if data["error"] != nil {
		return Result{}, responseFailure(data)
	}

	if status := asString(data["status"]); status != "" && status != "completed" {
		return Result{}, responseFailure(data)
	}

	var result Result

	for _, item := range asArray(data["output"]) {
		item := asObject(item)

		switch asString(item["type"]) {
		case "message":
			for _, part := range asArray(item["content"]) {
				part := asObject(part)
				if asString(part["type"]) == "output_text" {
					result.Text += asString(part["text"])
				} else if asString(part["type"]) == "refusal" {
					result.Refused = true
					result.Text += asString(part["refusal"])
				}
			}
		case "function_call", "custom_tool_call":
			result.UnexpectedToolCall = true
		}
	}

	readUsage(&result, data, protocolResponses)

	return result, nil
}
