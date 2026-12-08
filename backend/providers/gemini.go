package providers

import (
	"context"
	"errors"
	"net/url"
)

func (client *HTTPClient) gemini(ctx context.Context, request Request) (Result, error) {
	contents := make([]any, 0, len(request.Messages))
	for _, message := range request.Messages {
		role := conversationRole(message.Role)
		if role == "assistant" {
			role = "model"
		}
		contents = append(contents, map[string]any{"role": role, "parts": []any{map[string]any{"text": message.Content}}})
	}

	body := map[string]any{
		"contents":          contents,
		"systemInstruction": map[string]any{"parts": []any{map[string]any{"text": request.System}}},
	}

	endpoint := "/models/" + url.PathEscape(request.Model.ID) + ":generateContent"

	applyReasoning(body, request, protocolGenerateContent)
	if request.MaxOutputTokens > 0 {
		generation := asObject(body["generationConfig"])
		generation["maxOutputTokens"] = request.MaxOutputTokens
		body["generationConfig"] = generation
	}
	data, err := client.post(ctx, request.Config, endpoint, body, request.stream(protocolGenerateContent))
	if err != nil {
		return Result{}, err
	}

	candidates := asArray(data["candidates"])
	if len(candidates) == 0 {
		return Result{}, errors.New("Gemini returned no candidates")
	}

	candidate := asObject(candidates[0])
	content := asObject(candidate["content"])
	result := Result{Truncated: candidate["finishReason"] == "MAX_TOKENS"}

	for _, part := range asArray(content["parts"]) {
		part := asObject(part)
		if part["thought"] != true {
			result.Text += asString(part["text"])
		}

		if part["functionCall"] != nil {
			result.UnexpectedToolCall = true
		}
	}

	readUsage(&result, data, protocolGenerateContent)

	return result, nil
}
