package agent

import (
	"encoding/json"
	"fmt"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

// Read call identities without reconstructing provider wire items. Reasoning
// signatures, phases and encrypted state remain untouched during normal replay.
func storedCalls(message domain.Message) []providers.Call {
	var wire any
	if json.Unmarshal([]byte(message.Wire), &wire) != nil {
		return nil
	}

	entries, _ := wire.([]any)

	if object, ok := wire.(map[string]any); ok {
		switch {
		case object["tool_calls"] != nil:
			entries, _ = object["tool_calls"].([]any)
		case object["parts"] != nil:
			entries, _ = object["parts"].([]any)
		default:
			entries = []any{object}
		}
	}

	calls := []providers.Call{}
	for index, value := range entries {
		entry, ok := value.(map[string]any)
		if !ok {
			continue
		}

		function := entry
		id := stringArg(entry, "call_id")
		if id == "" {
			id = stringArg(entry, "id")
		}

		if nested, ok := entry["function"].(map[string]any); ok {
			function = nested
		}

		if nested, ok := entry["functionCall"].(map[string]any); ok {
			function = nested
			id = fmt.Sprintf("gemini-%d", index)
		}

		name := stringArg(function, "name")
		if name == "" || id == "" {
			continue
		}

		arguments := function["arguments"]
		if arguments == nil {
			arguments = function["input"]
		}

		if arguments == nil {
			arguments = function["args"]
		}

		var values map[string]any

		if text, ok := arguments.(string); ok {
			_ = decode(text, &values)
		} else {
			values, _ = arguments.(map[string]any)
		}

		calls = append(calls, providers.Call{ID: id, Name: name, Arguments: values})
	}

	return calls
}
