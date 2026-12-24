//go:build cgo

package codexproxy

import (
	"context"
	"fmt"
	"strings"
	"unicode/utf8"

	"github.com/lklehnert/zentrale/domain"
)

func Seed(ctx context.Context, rpc RPC, threadID string, messages []domain.Message, summary string, byteBudget int) error {
	items := seedHistory(messages, summary, byteBudget)
	if len(items) == 0 {
		return nil
	}
	return rpc.Call(ctx, "thread/inject_items", map[string]any{"threadId": threadID, "items": items}, nil)
}

const (
	historyLimit = 64
	historyBytes = 24 * 1024
	summaryBytes = 4 * 1024
)

type historyContent struct {
	Type string `json:"type"`
	Text string `json:"text"`
}

type historyItem struct {
	Type    string           `json:"type"`
	Role    string           `json:"role"`
	Content []historyContent `json:"content"`
}

func historyMessage(role, text string) historyItem {
	contentType := "input_text"
	if role == "assistant" {
		contentType = "output_text"
	}
	return historyItem{
		Type: "message", Role: role,
		Content: []historyContent{{Type: contentType, Text: text}},
	}
}

func historyText(message domain.Message) string {
	var text strings.Builder
	text.WriteString(message.Content)
	for _, attachment := range message.Attachments {
		fmt.Fprintf(&text, "\n[Historical Zentrale attachment %q, ID %q]", attachment.Name, attachment.ID)
	}
	return text.String()
}

func fitText(text string, limit int) string {
	if len(text) <= limit {
		return text
	}
	const marker = "\n[Excerpt. Full text in the Zentrale transcript.]"
	if limit <= len(marker) {
		return ""
	}
	end := limit - len(marker)
	for end > 0 && !utf8.RuneStart(text[end]) {
		end--
	}
	return text[:end] + marker
}

// seedHistory keeps the visible dialogue roles. The old summary, if needed,
// is historical assistant output and carries no system or tool privileges.
func seedHistory(messages []domain.Message, summary string, byteBudget int) []historyItem {
	budget := min(byteBudget, historyBytes)
	if budget <= 0 {
		return nil
	}
	total := 0
	for _, message := range messages {
		total += len(historyText(message))
	}
	prefix := fitText(strings.TrimSpace(summary), min(summaryBytes, budget/4))
	if len(messages) < historyLimit && total <= budget {
		prefix = ""
	}

	var items []historyItem
	if prefix != "" {
		prefix = "Prior assistant summary from the Zentrale transcript:\n" + prefix
		items = append(items, historyMessage("assistant", prefix))
		budget -= len(prefix)
	}
	end := len(messages)
	start := end
	for start > 0 {
		text := historyText(messages[start-1])
		if len(text) > budget {
			break
		}
		budget -= len(text)
		start--
	}
	if start > 0 {
		message := messages[start-1]
		if text := fitText(historyText(message), budget); text != "" {
			items = append(items, historyMessage(message.Role, text))
		}
	}
	for _, message := range messages[start:end] {
		items = append(items, historyMessage(message.Role, historyText(message)))
	}
	return items
}
