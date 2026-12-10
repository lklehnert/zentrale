package providers

import "strings"

type chatStream struct {
	text, refusal strings.Builder
	usage         any
	finish        string
	toolCall      bool
}

func (stream *chatStream) consume(event map[string]any) (bool, error) {
	if event["usage"] != nil {
		stream.usage = event["usage"]
	}
	for _, value := range asArray(event["choices"]) {
		choice := asObject(value)
		if asInt(choice["index"]) != 0 {
			continue
		}
		if reason := asString(choice["finish_reason"]); reason != "" {
			stream.finish = reason
		}
		delta := asObject(choice["delta"])
		stream.text.WriteString(chatVisibleText(delta["content"]))
		stream.refusal.WriteString(asString(delta["refusal"]))
		stream.toolCall = stream.toolCall || len(asArray(delta["tool_calls"])) > 0 || delta["function_call"] != nil
	}
	return false, nil
}

func (stream *chatStream) result() (map[string]any, error) {
	data := map[string]any{"usage": stream.usage}
	switch stream.finish {
	case "stop", "tool_calls", "function_call":
	case "":
		return nil, errStreamInterrupted
	default:
		return nil, streamFailure(stream.finish, data, protocolChatCompletions)
	}
	message := map[string]any{"content": stream.text.String(), "refusal": stream.refusal.String()}
	if stream.toolCall {
		message["function_call"] = true
	}
	data["choices"] = []any{map[string]any{"message": message, "finish_reason": stream.finish}}
	return data, nil
}
