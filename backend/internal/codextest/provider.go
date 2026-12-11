// Package codextest provides a local Responses endpoint for App Server tests.
package codextest

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func Require(t *testing.T) {
	t.Helper()
	if os.Getenv("ZENTRALE_CODEX_INTEGRATION") == "" {
		t.Skip("requires the pinned Codex binary and loopback HTTP")
	}
}

// Responses adapts the tests' scripted providers to the Responses wire format.
// The installed Codex owns the turns, requests, and tool calls.
func Responses(t *testing.T, model providers.Client) string {
	t.Helper()
	Require(t)
	var sequence atomic.Int64
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if !strings.HasSuffix(r.URL.Path, "/responses") {
			http.NotFound(w, r)
			return
		}
		var wire struct {
			Model        string
			Instructions string
			Tools        []tool
			Input        []struct {
				Type, Role string
				CallID     string `json:"call_id"`
				Content    []struct{ Type, Text string }
				Tools      []tool
				Output     json.RawMessage
			}
		}
		if err := json.NewDecoder(r.Body).Decode(&wire); err != nil {
			t.Errorf("decode Responses request: %v", err)
			http.Error(w, "bad fixture request", http.StatusBadRequest)
			return
		}
		id := fmt.Sprintf("fixture-%d", sequence.Add(1))
		w.Header().Set("Content-Type", "text/event-stream")
		event := func(kind string, values map[string]any) {
			values["type"] = kind
			data, _ := json.Marshal(values)
			_, _ = fmt.Fprintf(w, "data: %s\n\n", data)
			_ = http.NewResponseController(w).Flush()
		}
		event("response.created", map[string]any{"response": map[string]string{"id": id}})
		request := providers.Request{System: wire.Instructions, Model: domain.LanguageModel{ID: wire.Model}}
		namespaced := make(map[string][2]string)
		addTools := func(tools []tool) {
			for _, spec := range tools {
				request.Tools = append(request.Tools, providers.Tool{
					Name: spec.Name, Description: spec.Description, Schema: spec.Parameters,
				})
				for _, member := range spec.Tools {
					name := spec.Name + "__" + member.Name
					namespaced[name] = [2]string{spec.Name, member.Name}
					request.Tools = append(request.Tools, providers.Tool{
						Name: name, Description: member.Description, Schema: member.Parameters,
					})
				}
			}
		}
		addTools(wire.Tools)
		for _, item := range wire.Input {
			switch item.Type {
			case "message":
				var value strings.Builder
				for _, part := range item.Content {
					value.WriteString(part.Text)
				}
				if item.Role == "developer" || item.Role == "system" {
					request.System += "\n" + value.String()
				} else {
					request.Messages = append(request.Messages, domain.Message{Role: item.Role, Content: value.String()})
				}
			case "additional_tools":
				addTools(item.Tools)
			case "function_call_output", "custom_tool_call_output":
				var value string
				if json.Unmarshal(item.Output, &value) != nil {
					value = string(item.Output)
				}
				request.Messages = append(request.Messages, domain.Message{Role: "tool", CallID: item.CallID, Content: value})
			}
		}
		started := false
		request.OnText = func(text string) {
			if !started {
				started = true
				event("response.output_item.added", map[string]any{"output_index": 0, "item": map[string]any{
					"type": "message", "id": id + "-message", "role": "assistant", "status": "in_progress", "content": []any{},
				}})
			}
			event("response.output_text.delta", map[string]any{
				"item_id": id + "-message", "output_index": 0, "content_index": 0, "delta": text,
			})
		}
		result, err := model.Complete(r.Context(), request)
		if err != nil {
			if r.Context().Err() == nil {
				event("error", map[string]any{"message": err.Error(), "code": "fixture_error"})
			}
			return
		}
		if result.Text != "" {
			event("response.output_item.done", map[string]any{"item": map[string]any{
				"type": "message", "id": id + "-message", "role": "assistant", "status": "completed",
				"content": []map[string]string{{"type": "output_text", "text": result.Text}},
			}})
		}
		for _, call := range result.Calls {
			arguments, _ := json.Marshal(call.Arguments)
			item := map[string]any{
				"type": "function_call", "name": call.Name, "call_id": call.ID, "arguments": string(arguments),
			}
			if scoped, ok := namespaced[call.Name]; ok {
				item["namespace"], item["name"] = scoped[0], scoped[1]
			}
			event("response.output_item.done", map[string]any{"item": item})
		}
		event("response.completed", map[string]any{"response": map[string]any{
			"id": id, "usage": map[string]any{
				"input_tokens": result.InputTokens, "output_tokens": result.OutputTokens,
				"total_tokens":         result.InputTokens + result.OutputTokens,
				"input_tokens_details": map[string]int{"cached_tokens": result.CachedTokens},
			},
		}})
	}))
	t.Cleanup(server.Close)
	return server.URL + "/v1"
}

type tool struct {
	Name, Description string
	Parameters        map[string]any
	Tools             []tool
}
