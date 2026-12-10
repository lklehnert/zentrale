package providers

import (
	"errors"
	"strings"
)

type anthropicStream struct {
	message           map[string]any
	open              map[int]bool
	text              strings.Builder
	toolCall, stopped bool
}

func (stream *anthropicStream) consume(event map[string]any) (bool, error) {
	index := asInt(event["index"])
	switch asString(event["type"]) {
	case "message_start":
		stream.message = asObject(event["message"])
	case "content_block_start":
		stream.open[index] = true
		block := asObject(event["content_block"])
		switch block["type"] {
		case "text":
			stream.text.WriteString(asString(block["text"]))
		case "tool_use", "server_tool_use":
			stream.toolCall = true
		}
	case "content_block_delta":
		if !stream.open[index] {
			return false, errors.New("provider streamed a missing content block")
		}
		delta := asObject(event["delta"])
		if delta["type"] == "text_delta" {
			stream.text.WriteString(asString(delta["text"]))
		}
	case "content_block_stop":
		delete(stream.open, index)
	case "message_delta":
		if stream.message == nil {
			return false, errStreamInterrupted
		}
		stream.message["stop_reason"] = asObject(event["delta"])["stop_reason"]
		usage := asObject(stream.message["usage"])
		for key, value := range asObject(event["usage"]) {
			usage[key] = value
		}
		stream.message["usage"] = usage
	case "message_stop":
		stream.stopped = true
		return true, nil
	}
	return false, nil
}

func (stream *anthropicStream) result() (map[string]any, error) {
	if !stream.stopped || len(stream.open) != 0 || stream.message == nil {
		return nil, errStreamInterrupted
	}
	switch reason := asString(stream.message["stop_reason"]); reason {
	case "model_context_window_exceeded", "max_tokens":
		return nil, streamFailure(reason, stream.message, protocolMessages)
	}
	parts := []any{map[string]any{"type": "text", "text": stream.text.String()}}
	if stream.toolCall {
		parts = append(parts, map[string]any{"type": "tool_use"})
	}
	stream.message["content"] = parts
	return stream.message, nil
}
