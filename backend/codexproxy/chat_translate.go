package codexproxy

import (
	"crypto/rand"
	"encoding/json"
	"errors"
	"strings"
)

type wireObject = map[string]any

func wireText(v any) string    { text, _ := v.(string); return text }
func wireMap(v any) wireObject { obj, _ := v.(wireObject); return obj }
func wireArray(v any) []any    { items, _ := v.([]any); return items }

type chatTool struct {
	namespace, name string
	custom          bool
}

func (tool chatTool) alias() string {
	if tool.namespace == "" {
		return tool.name
	}
	return tool.namespace + "__" + tool.name
}

type chatTools map[string]chatTool

// Only report names from the request's tool list. Provider output (including
// an invented function name) may contain private content.
type toolCallError struct {
	reason, tool string
}

func (e *toolCallError) Error() string { return "invalid provider tool call: " + e.reason }

// Some Chat Completions servers return a JSON object or encode it twice.
// Never repair fragments of a command or infer missing argument values.
func toolArguments(value any) (string, wireObject) {
	if obj := wireMap(value); obj != nil {
		encoded, err := json.Marshal(obj)
		if err == nil {
			return string(encoded), obj
		}
		return "", nil
	}
	args := strings.TrimSpace(wireText(value))
	if strings.HasPrefix(args, `"`) {
		var decoded string
		if json.Unmarshal([]byte(args), &decoded) != nil {
			return "", nil
		}
		args = decoded
	}
	var parsed wireObject
	if json.Unmarshal([]byte(args), &parsed) != nil {
		return "", nil
	}
	return args, parsed
}

func (tools chatTools) add(specs []any, namespace string, definitions *[]wireObject) error {
	for _, raw := range specs {
		spec := wireMap(raw)
		if spec["type"] == "namespace" {
			if namespace != "" {
				return errors.New("nested tool namespaces are unsupported")
			}
			if err := tools.add(wireArray(spec["tools"]), wireText(spec["name"]), definitions); err != nil {
				return err
			}
			continue
		}
		tool := chatTool{namespace: namespace, name: wireText(spec["name"]), custom: spec["type"] == "custom"}
		if tool.name == "" || !tool.custom && spec["type"] != "function" {
			// Hosted Responses-only tools cannot be executed by a chat endpoint.
			continue
		}
		alias := tool.alias()
		if previous, ok := tools[alias]; ok {
			if previous != tool {
				return errors.New("ambiguous tool name")
			}
			continue
		}
		tools[alias] = tool
		fn := wireObject{"name": alias, "description": wireText(spec["description"]), "parameters": spec["parameters"]}
		if tool.custom {
			description := wireText(fn["description"])
			if grammar := wireText(wireMap(spec["format"])["definition"]); grammar != "" {
				description += "\nInput grammar:\n" + grammar
			}
			fn["description"] = description
			fn["parameters"] = wireObject{
				"type":                 "object",
				"properties":           wireObject{"input": wireObject{"type": "string"}},
				"required":             []string{"input"},
				"additionalProperties": false,
			}
		}
		*definitions = append(*definitions, wireObject{"type": "function", "function": fn})
	}
	return nil
}

func chatContent(value any) (any, error) {
	if plain, ok := value.(string); ok {
		return plain, nil
	}
	parts, ok := value.([]any)
	if !ok {
		return nil, errors.New("invalid message content")
	}
	var content []wireObject
	var text strings.Builder
	images := false
	for _, raw := range parts {
		part := wireMap(raw)
		switch part["type"] {
		case "input_text", "output_text", "text":
			chunk := wireText(part["text"])
			text.WriteString(chunk)
			content = append(content, wireObject{"type": "text", "text": chunk})
		case "input_image":
			url := wireText(part["image_url"])
			if !strings.HasPrefix(url, "data:image/") {
				return nil, errors.New("only inline image inputs are supported")
			}
			images = true
			content = append(content, wireObject{"type": "image_url", "image_url": wireObject{"url": url}})
		default:
			return nil, errors.New("unsupported message content")
		}
	}
	if images {
		return content, nil
	}
	return text.String(), nil
}

func translateRequest(request wireObject) (wireObject, chatTools, error) {
	if request["previous_response_id"] != nil {
		return nil, nil, errors.New("full conversation history required")
	}

	chat := wireObject{"model": request["model"], "stream": false}
	tools := chatTools{}
	var definitions, messages []wireObject
	if err := tools.add(wireArray(request["tools"]), "", &definitions); err != nil {
		return nil, nil, err
	}
	if instructions := wireText(request["instructions"]); instructions != "" {
		messages = append(messages, wireObject{"role": "system", "content": instructions})
	}

	input := wireArray(request["input"])
	if plain, ok := request["input"].(string); ok {
		input = []any{wireObject{"type": "message", "role": "user", "content": plain}}
	}
	for _, raw := range input {
		item := wireMap(raw)
		switch item["type"] {
		case "message", nil:
			role := wireText(item["role"])
			if role == "developer" {
				role = "system"
			}
			if role != "system" && role != "assistant" && role != "user" {
				return nil, nil, errors.New("unsupported message role")
			}
			content, err := chatContent(item["content"])
			if err != nil {
				return nil, nil, err
			}
			messages = append(messages, wireObject{"role": role, "content": content})
		case "function_call", "custom_tool_call":
			tool := chatTool{namespace: wireText(item["namespace"]), name: wireText(item["name"])}
			args := wireText(item["arguments"])
			if item["type"] == "custom_tool_call" {
				encoded, _ := json.Marshal(wireObject{"input": item["input"]})
				args = string(encoded)
			}
			call := wireObject{"id": item["call_id"], "type": "function", "function": wireObject{"name": tool.alias(), "arguments": args}}
			if len(messages) == 0 || messages[len(messages)-1]["role"] != "assistant" {
				messages = append(messages, wireObject{"role": "assistant", "content": nil})
			}
			last := messages[len(messages)-1]
			last["tool_calls"] = append(wireArray(last["tool_calls"]), call)
		case "function_call_output", "custom_tool_call_output":
			content, err := chatContent(item["output"])
			if err != nil {
				return nil, nil, err
			}
			// Codex injects the active goal into resumed turns as a named
			// context item. It has no preceding tool call. Chat Completions
			// requires a matching call ID for every message with role tool.
			if strings.TrimSpace(wireText(item["call_id"])) == "" {
				if item["type"] != "function_call_output" || item["namespace"] != "agent" || item["name"] != "goal_objective" {
					return nil, nil, errors.New("tool output without a call ID")
				}
				messages = append(messages, wireObject{"role": "user", "content": content})
				continue
			}
			messages = append(messages, wireObject{"role": "tool", "tool_call_id": item["call_id"], "content": content})
		case "additional_tools":
			if err := tools.add(wireArray(item["tools"]), "", &definitions); err != nil {
				return nil, nil, err
			}
		case "reasoning":
			// Opaque Responses reasoning is not portable across models.
		default:
			return nil, nil, errors.New("unsupported Responses input item")
		}
	}
	if len(messages) == 0 {
		return nil, nil, errors.New("empty conversation")
	}

	chat["messages"] = messages
	if len(definitions) > 0 {
		if messages[0]["role"] == "system" {
			if instructions, ok := messages[0]["content"].(string); ok {
				messages[0]["content"] = instructions + "\nFor tool calls, use only the exact function names supplied here, with unique call IDs. Use one JSON object per call and escape newlines, quotes and backslashes in code strings."
			}
		}
		chat["tools"] = definitions
		switch request["tool_choice"] {
		case "auto", "none", "required":
			chat["tool_choice"] = request["tool_choice"]
		}
	}
	if limit := request["max_output_tokens"]; limit != nil {
		chat["max_tokens"] = limit
	}
	if effort := wireText(wireMap(request["reasoning"])["effort"]); effort != "" && effort != "none" {
		chat["reasoning_effort"] = effort
	}

	format := wireMap(wireMap(request["text"])["format"])
	switch format["type"] {
	case "json_schema":
		schema := wireObject{"name": format["name"], "schema": format["schema"]}
		if strict, ok := format["strict"].(bool); ok {
			schema["strict"] = strict
		}
		chat["response_format"] = wireObject{"type": "json_schema", "json_schema": schema}
	case "json_object":
		chat["response_format"] = wireObject{"type": "json_object"}
	}
	return chat, tools, nil
}

func translateResponse(model string, result wireObject, tools chatTools) (wireObject, error) {
	choices := wireArray(result["choices"])
	if len(choices) == 0 {
		return nil, errors.New("chat provider returned no choices")
	}
	choice := wireMap(choices[0])
	switch choice["finish_reason"] {
	case "length":
		return nil, errors.New("chat provider output limit reached")
	case "error", "content_filter":
		return nil, errors.New("chat provider did not complete the response")
	}

	message := wireMap(choice["message"])
	id := "resp_" + rand.Text()
	var output []wireObject
	text := wireText(message["content"])
	if parts := wireArray(message["content"]); len(parts) > 0 {
		content, err := chatContent(parts)
		if err != nil {
			return nil, err
		}
		text = wireText(content)
	}
	if text == "" {
		text = wireText(message["refusal"])
	}
	if text != "" {
		output = append(output, wireObject{
			"type": "message", "id": "msg_" + rand.Text(),
			"status": "completed", "role": "assistant",
			"content": []wireObject{{"type": "output_text", "text": text, "annotations": []any{}}},
		})
	}

	// Only return tool calls that the App Server actually advertised.
	calls := wireArray(message["tool_calls"])
	if (message["tool_calls"] != nil && calls == nil) || (choice["finish_reason"] == "tool_calls" && len(calls) == 0) {
		return nil, &toolCallError{reason: "expected a tool_calls array with calls"}
	}
	seen := map[string]bool{}
	for _, raw := range calls {
		call := wireMap(raw)
		fn := wireMap(call["function"])
		tool, ok := tools[wireText(fn["name"])]
		if !ok {
			return nil, &toolCallError{reason: "tool is not in the supplied list"}
		}
		callID := wireText(call["id"])
		if strings.TrimSpace(callID) == "" {
			return nil, &toolCallError{reason: "missing call ID", tool: tool.alias()}
		}
		if seen[callID] {
			return nil, &toolCallError{reason: "duplicate call ID", tool: tool.alias()}
		}
		args, parsed := toolArguments(fn["arguments"])
		if parsed == nil {
			return nil, &toolCallError{reason: "arguments must be a JSON object", tool: tool.alias()}
		}
		seen[callID] = true
		item := wireObject{"status": "completed", "id": "fc_" + rand.Text(), "call_id": callID, "name": tool.name}
		if tool.namespace != "" {
			item["namespace"] = tool.namespace
		}
		if tool.custom {
			input, ok := parsed["input"].(string)
			if !ok {
				return nil, &toolCallError{reason: "custom tool requires a string input field", tool: tool.alias()}
			}
			item["type"], item["input"] = "custom_tool_call", input
		} else {
			item["type"], item["arguments"] = "function_call", args
		}
		output = append(output, item)
	}
	if len(output) == 0 {
		return nil, errors.New("chat provider returned no usable output")
	}

	response := wireObject{"id": id, "object": "response", "model": model, "status": "completed", "output": output}
	if usage := wireMap(result["usage"]); usage != nil {
		in, _ := usage["prompt_tokens"].(float64)
		out, _ := usage["completion_tokens"].(float64)
		cached, _ := wireMap(usage["prompt_tokens_details"])["cached_tokens"].(float64)
		reasoning, _ := wireMap(usage["completion_tokens_details"])["reasoning_tokens"].(float64)
		response["usage"] = wireObject{
			"input_tokens":          in,
			"output_tokens":         out,
			"total_tokens":          in + out,
			"input_tokens_details":  wireObject{"cached_tokens": cached},
			"output_tokens_details": wireObject{"reasoning_tokens": reasoning},
		}
	}
	return response, nil
}
