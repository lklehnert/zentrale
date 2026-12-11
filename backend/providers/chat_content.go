package providers

import "strings"

// Mistral reasoning models switch between typed content blocks and strings
// while streaming. Only ordinary text belongs in the visible answer.
func chatVisibleText(value any) string {
	if text, ok := value.(string); ok {
		return text
	}

	var text strings.Builder

	for _, value := range asArray(value) {
		part := asObject(value)
		if part["type"] == "text" {
			text.WriteString(asString(part["text"]))
		}
	}

	return text.String()
}
