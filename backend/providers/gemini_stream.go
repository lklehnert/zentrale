package providers

import "strings"

type geminiStream struct {
	text     strings.Builder
	usage    any
	finish   string
	toolCall bool
}

func (stream *geminiStream) consume(event map[string]any) (bool, error) {
	if event["usageMetadata"] != nil {
		stream.usage = event["usageMetadata"]
	}
	for _, value := range asArray(event["candidates"]) {
		candidate := asObject(value)
		if asInt(candidate["index"]) != 0 {
			continue
		}
		if reason := asString(candidate["finishReason"]); reason != "" {
			stream.finish = reason
		}
		for _, item := range asArray(asObject(candidate["content"])["parts"]) {
			part := asObject(item)
			if part["thought"] != true {
				stream.text.WriteString(asString(part["text"]))
			}
			stream.toolCall = stream.toolCall || part["functionCall"] != nil
		}
	}
	return false, nil
}

func (stream *geminiStream) result() (map[string]any, error) {
	data := map[string]any{"usageMetadata": stream.usage}
	switch stream.finish {
	case "STOP":
	case "":
		return nil, errStreamInterrupted
	default:
		return nil, streamFailure(stream.finish, data, protocolGenerateContent)
	}
	parts := []any{map[string]any{"text": stream.text.String()}}
	if stream.toolCall {
		parts = append(parts, map[string]any{"functionCall": true})
	}
	data["candidates"] = []any{map[string]any{"content": map[string]any{"parts": parts}}}
	return data, nil
}
