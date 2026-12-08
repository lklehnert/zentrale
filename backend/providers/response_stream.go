package providers

import (
	"bufio"
	"encoding/json"
	"errors"
	"io"
	"strings"
)

type streamRequest struct {
	protocol      inferenceProtocol
	singleAttempt bool
}

func (request Request) stream(protocol inferenceProtocol) streamRequest {
	return streamRequest{protocol: protocol, singleAttempt: request.SingleAttempt}
}

var errStreamInterrupted = errors.New("provider stream ended before completion")

type streamAccumulator interface {
	consume(map[string]any) (bool, error)
	result() (map[string]any, error)
}

// Each protocol collects completed text and reported usage from SSE.
func readProviderStream(body io.Reader, request streamRequest) (map[string]any, error) {
	var accumulator streamAccumulator

	switch request.protocol {
	case protocolResponses:
		accumulator = &responsesStream{}
	case protocolMessages:
		accumulator = &anthropicStream{open: map[int]bool{}}
	case protocolGenerateContent:
		accumulator = &geminiStream{}
	default:
		accumulator = &chatStream{}
	}

	scanner := bufio.NewScanner(io.LimitReader(body, 32*1024*1024+1))
	scanner.Buffer(make([]byte, 64*1024), maximumJSONResponseBytes)

	var data []string
	var eventName string

	consume := func(atEOF bool) (bool, error) {
		if len(data) == 0 {
			eventName = ""

			return false, nil
		}

		encoded := strings.Join(data, "\n")
		data = nil

		if encoded == "[DONE]" {
			return true, nil
		}

		var event map[string]any
		if err := json.Unmarshal([]byte(encoded), &event); err != nil || event == nil {
			if atEOF && truncatedProviderJSON([]byte(encoded)) {
				return false, errStreamInterrupted
			}

			return false, errors.New("invalid provider stream event")
		}

		if asString(event["type"]) == "" && eventName != "" {
			event["type"] = eventName
		}

		eventName = ""

		if event["error"] != nil || event["type"] == "error" {
			return false, responseFailure(event)
		}

		return accumulator.consume(event)
	}

	for scanner.Scan() {
		line := strings.TrimPrefix(scanner.Text(), "\xef\xbb\xbf")
		if line == "" {
			done, err := consume(false)
			if err != nil {
				return nil, err
			}

			if done {
				return accumulator.result()
			}
		} else if strings.HasPrefix(line, "data:") {
			data = append(data, strings.TrimPrefix(strings.TrimPrefix(line, "data:"), " "))
		} else if strings.HasPrefix(line, "event:") {
			eventName = strings.TrimSpace(strings.TrimPrefix(line, "event:"))
		}
	}

	if err := scanner.Err(); err != nil {
		return nil, err
	}

	if _, err := consume(true); err != nil {
		return nil, err
	}

	return accumulator.result()
}

type responsesStream struct {
	completed map[string]any
}

func (stream *responsesStream) consume(event map[string]any) (bool, error) {
	switch asString(event["type"]) {
	case "response.completed":
		completed, valid := event["response"].(map[string]any)
		if !valid {
			return false, errors.New("invalid completed provider response")
		}

		stream.completed = completed

		return true, nil

	case "response.failed", "response.incomplete":
		return false, responseFailure(event)
	}

	return false, nil
}

func (stream *responsesStream) result() (map[string]any, error) {
	if stream.completed == nil {
		return nil, errStreamInterrupted
	}

	return stream.completed, nil
}

func streamFailure(reason string, data map[string]any, protocol inferenceProtocol) error {
	failure := &ResponseError{Reason: reason}
	if IsOutputLimitError(failure) {
		readUsage(&failure.usage, data, protocol)
	}
	return failure
}
