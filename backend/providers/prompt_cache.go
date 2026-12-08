package providers

import "context"

func reusablePrompt(request Request) bool {
	return request.CacheKey != "" && !request.SingleAttempt && request.Config.PromptCacheMode != "off"
}

func ephemeralCache() map[string]any {
	return map[string]any{"type": "ephemeral"}
}

// Retry only an explicitly rejected cache hint, before any text was published.
// A gateway may support one hint but reject another, so downgrade individually.
func (client *HTTPClient) postWithCacheHints(ctx context.Context, request Request, protocol inferenceProtocol, endpoint string, body, hints map[string]any) (map[string]any, error) {
	for field, value := range hints {
		if !client.featureDisabled(request, field) {
			body[field] = value
		}
	}

	stream := request.stream(protocol)
	for {
		data, err := client.post(ctx, request.Config, endpoint, body, stream)
		if err == nil || len(hints) == 0 {
			return data, err
		}
		field := rejectedRequestParameter(err)
		if hints[field] == nil || body[field] == nil {
			return data, err
		}
		client.disableFeature(request, field)
		delete(body, field)
	}
}
