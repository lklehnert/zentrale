package codexproxy

import "strings"

type webProvider uint8

const (
	webFallback webProvider = iota
	webOpenAIResponses
	webCodexSearch
	webOpenRouter
)

const openRouterURL = "https://openrouter.ai/api/v1"

// Select against the actual endpoint. Responses compatibility by itself does
// not establish support for provider-operated tools.
func (session Session) webProvider() webProvider {
	if !session.EnableWeb {
		return webFallback
	}
	provider := session.Provider
	endpoint := strings.TrimRight(provider.BaseURL, "/")
	switch provider.Kind {
	case "openrouter":
		if (endpoint == openRouterURL || endpoint == "") && provider.Credential != "" {
			return webOpenRouter
		}
	case "openai":
		if endpoint == "https://chatgpt.com/backend-api/codex" || endpoint == "" && provider.AuthMode == "device" {
			return webCodexSearch
		}
		if endpoint == "https://api.openai.com/v1" || endpoint == "" {
			return webOpenAIResponses
		}
	}
	return webFallback
}

// ProviderWebTools reports which of the two app tools the session can omit.
func (session Session) ProviderWebTools() (search, fetch bool) {
	native := session.webProvider() != webFallback
	return native, native
}
