package providers

import "net/http"

// ApplyRetentionPolicy is shared by auxiliary inference and the App Server
// proxy. An upstream refusal must never cause a retry without these settings.
func ApplyRetentionPolicy(kind string, body map[string]any) {
	switch kind {
	case "openrouter":
		routing := asObject(body["provider"])
		routing["zdr"] = true
		body["provider"] = routing
		body["store"] = false
	case "litellm":
		// Redacts proxy logging. The upstream still needs its own retention policy.
		body["no-log"] = true
	}
}

func ApplyPrivacyHeaders(kind string, header http.Header) {
	switch kind {
	case "commandcode":
		header.Set("x-cmd-zdr", "1")
	case "litellm":
		header.Set("x-litellm-enable-message-redaction", "true")
	}
}
