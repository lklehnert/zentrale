package modelcatalog

import (
	"math"
	"slices"
	"strconv"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

// Account discovery determines availability. Metadata never introduces an ID that
// was absent from the account's response.
func decodeModel(provider domain.Provider, record map[string]any) (domain.LanguageModel, bool) {
	if provider.Kind == "featherless" && record["available_on_current_plan"] == false {
		return domain.LanguageModel{}, false
	}
	id := text(record["id"])
	name := text(record["name"])

	// Model discovery is a usability filter. Inference still requires fresh
	// evidence from the SDK, even for cached or manually selected IDs.
	switch provider.Kind {
	case "redpill":
		if record["is_tee"] != true || !slices.Contains(array(record["providers"]), any("phala")) ||
			!slices.Contains(array(record["supported_endpoints"]), any("/v1/chat/completions")) ||
			!slices.Contains(array(record["output_modalities"]), any("text")) {
			return domain.LanguageModel{}, false
		}
	case "nearai":
		if record["owned_by"] != "nearai" || record["is_ready"] == false ||
			!slices.Contains(array(record["output_modalities"]), any("text")) || len(array(record["supported_features"])) == 0 {
			return domain.LanguageModel{}, false
		}
	case "lebrel":
		// Only this edition has a pinned node release in lebrel-encrypted.
		if id != "lebrel/deepseek-v4.1-flash-uncensored" {
			return domain.LanguageModel{}, false
		}
		if label := text(object(record["lebrel"])["display_name"]); label != "" {
			name = label
		}
	case "privatemode":
		if !slices.Contains(array(record["tasks"]), any("generate")) {
			return domain.LanguageModel{}, false
		}
	case "computecheap":
		if !isTextModel(id) || record["available"] == false {
			return domain.LanguageModel{}, false
		}
	}

	if provider.Kind == "gemini" {
		id = strings.TrimPrefix(name, "models/")
		name = text(record["displayName"])
		supportsGeneration := false

		for _, method := range array(record["supportedGenerationMethods"]) {
			supportsGeneration = supportsGeneration || method == "generateContent"
		}

		if !supportsGeneration {
			return domain.LanguageModel{}, false
		}
	}

	if provider.Kind == "openai" && provider.AuthMode == "device" {
		id = text(record["slug"])
		name = text(record["display_name"])

		// Codex's approval reviewer can be hidden from the normal chat picker.
		// Keep it only when this account actually returned the exact slug; do
		// not manufacture availability or expose unrelated hidden models.
		if record["visibility"] == "hidden" && id != "codex-auto-review" {
			return domain.LanguageModel{}, false
		}
	}

	if provider.Kind == "openai" && provider.AuthMode != "device" && !isTextModel(id) {
		return domain.LanguageModel{}, false
	}

	modalities := object(record["architecture"])["output_modalities"]
	if outputs := array(modalities); len(outputs) > 0 {
		textOutput := false

		for _, output := range outputs {
			textOutput = textOutput || output == "text"
		}

		if !textOutput {
			return domain.LanguageModel{}, false
		}
	}

	if id == "" {
		return domain.LanguageModel{}, false
	}

	if name == "" {
		name = text(record["display_name"])
	}

	if name == "" {
		name = id
	}

	switch provider.Kind {
	case "redpill", "nearai", "computecheap", "lebrel", "privatemode":
		variant := strings.ToLower(id + " " + name)
		if (record["uncensored"] == true || strings.Contains(variant, "abliterated") || strings.Contains(variant, "uncensored")) && !strings.Contains(strings.ToLower(name), "uncensored") {
			name += " · Uncensored"
		}
	}

	if record["lifecycle"] == "retired" {
		return domain.LanguageModel{}, false
	}

	capabilities := object(record["capabilities"])
	if chat, known := capabilities["completion_chat"].(bool); known && !chat {
		return domain.LanguageModel{}, false
	}

	model := domain.LanguageModel{ID: id, ProviderID: provider.ID, Name: name}
	if provider.Kind == "commandcode" {
		for _, endpoint := range array(record["supported_endpoints"]) {
			switch text(endpoint) {
			case "/messages":
				if model.InferenceEndpoint == "" {
					model.InferenceEndpoint = "/messages"
				}
			case "/chat/completions":
				model.InferenceEndpoint = "/chat/completions"
			}
		}
		if model.InferenceEndpoint == "" {
			return domain.LanguageModel{}, false
		}
	}
	model.ReasoningLevels = catalogReasoningLevels(record["supported_reasoning_levels"])

	for _, field := range []string{
		"context_length",
		"context_window",
		"max_context_length",
		"max_input_tokens",
		"inputTokenLimit",
	} {
		if limit := int(number(record[field])); limit > 0 {
			model.ContextWindow = limit
			break
		}
	}

	if provider.Kind == "lebrel" && model.ContextWindow == 0 {
		model.ContextWindow = 1048544
	}
	if provider.Kind == "privatemode" {
		effort := object(capabilities["effort"])
		for _, level := range []string{"low", "medium", "high"} {
			if object(effort[level])["supported"] == true && !slices.Contains(model.ReasoningLevels, level) {
				model.ReasoningLevels = append(model.ReasoningLevels, level)
			}
		}
	}
	if model.ContextWindow == 0 {
		model.ContextWindow = 32000
		model.MetadataEstimated = true
	}

	pricing := object(record["pricing"])
	inputPrice, inputKnown := pricePerMillion(pricing["prompt"])
	outputPrice, outputKnown := pricePerMillion(pricing["completion"])
	if inputKnown && outputKnown {
		model.InputPrice = inputPrice
		model.OutputPrice = outputPrice
		model.CachedPrice = inputPrice

		if cached, known := pricePerMillion(pricing["input_cache_read"]); known {
			model.CachedPrice = cached
		}

		model.PricesKnown = true
	}

	return model, true
}

// Native catalog entries carry effort objects, not a reasoning default. Keep
// only values supported by our existing ModelChoice vocabulary, preserving
// provider order and eliminating duplicates. A suggested default never changes
// the user's configured reasoning level or the regular approver default.
func catalogReasoningLevels(value any) []string {
	var levels []string
	seen := map[string]bool{}
	for _, entry := range array(value) {
		effort := text(object(entry)["effort"])
		switch effort {
		case "minimal", "low", "medium", "high", "xhigh":
			if !seen[effort] {
				seen[effort] = true
				levels = append(levels, effort)
			}
		}
	}
	return levels
}

func isTextModel(id string) bool {
	for _, marker := range []string{
		"embedding",
		"whisper",
		"tts",
		"dall-e",
		"sora",
		"image",
		"moderation",
		"realtime",
		"transcribe",
		"audio",
		"babbage",
		"davinci",
	} {
		if strings.Contains(strings.ToLower(id), marker) {
			return false
		}
	}

	return true
}

// Catalogs can mark dynamically routed or unknown rates with a negative value.
// Such markers must never turn into negative costs or apparent free inference.
func pricePerMillion(value any) (float64, bool) {
	var rate float64

	switch typed := value.(type) {
	case string:
		parsed, err := strconv.ParseFloat(typed, 64)
		if err != nil {
			return 0, false
		}

		rate = parsed
	case float64:
		rate = typed
	default:
		return 0, false
	}

	price := rate * 1000000
	if math.IsNaN(price) || math.IsInf(price, 0) || price < 0 || price > 1000000000 {
		return 0, false
	}

	return price, true
}
