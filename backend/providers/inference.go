package providers

/*
#include "../agent/libzentrale_engine.h"
#include <stdbool.h>
typedef struct ProviderStream ProviderStream;
ProviderStream *zentrale_stream_new(void);
void zentrale_stream_free(ProviderStream *);
char *zentrale_stream_line(ProviderStream *,_GoString_,_GoString_,bool);
char *zentrale_inference(_GoString_,_GoString_,_GoString_);
void zentrale_free(char *);
*/
import "C"

import (
	"bufio"
	"encoding/json"
	"errors"
	"io"
	"strings"
)

func (protocol inferenceProtocol) convert(operation string, source, destination any) error {
	encoded, err := json.Marshal(source)
	if err != nil {
		return err
	}
	raw := C.zentrale_inference(string(protocol), operation, string(encoded))
	if raw == nil {
		return errors.New("invalid inference payload")
	}
	defer C.zentrale_free(raw)
	return json.Unmarshal([]byte(C.GoString(raw)), destination)
}

func (protocol inferenceProtocol) body(request Request) (map[string]any, error) {
	// Credentials, OAuth state and raw provider messages never enter this adapter.
	messages := make([][2]string, len(request.Messages))
	for i, m := range request.Messages {
		messages[i] = [2]string{m.Role, m.Content}
	}
	var body map[string]any
	err := protocol.convert("request", map[string]any{
		"kind": request.Config.Kind, "device": request.Config.AuthMode == "device",
		"model": request.Model.ID, "levels": strings.Join(request.Model.ReasoningLevels, " "),
		"system": request.System, "messages": messages, "cache": request.CacheKey,
		"stop": request.StopSequences, "limit": request.MaxOutputTokens, "effort": request.ReasoningLevel,
	}, &body)
	return body, err
}

func (protocol inferenceProtocol) reply(data map[string]any) (Result, error) {
	if protocol == protocolResponses {
		if status := asString(data["status"]); data["error"] != nil || status != "" && status != "completed" {
			return Result{}, responseFailure(data)
		}
	}
	var reply struct {
		Result
		Error string
	}
	if err := protocol.convert("reply", data, &reply); err != nil {
		return Result{}, err
	}
	if reply.Error != "" {
		return Result{}, errors.New(reply.Error)
	}
	return reply.Result, nil
}

func ChatUsage(data map[string]any) Result {
	var usage Result
	readUsage(&usage, data, protocolChatCompletions)
	return usage
}

func readUsage(result *Result, data map[string]any, protocol inferenceProtocol) {
	key := "usage"
	if protocol == protocolGenerateContent {
		key = "usageMetadata"
	}
	if data[key] != nil {
		// Incomplete or invalid accounting remains unknown.
		var usage Result
		if protocol.convert("usage", data[key], &usage) == nil {
			*result = usage
		}
	}
}

var errStreamInterrupted = errors.New("provider stream ended before completion")

func readProviderStream(body io.Reader, protocol inferenceProtocol) (map[string]any, error) {
	stream := C.zentrale_stream_new()
	defer C.zentrale_stream_free(stream)
	input := &io.LimitedReader{R: body, N: 32<<20 + 1}
	scanner := bufio.NewScanner(input)
	scanner.Buffer(make([]byte, 64*1024), maximumJSONResponseBytes)
	for {
		line := ""
		eof := !scanner.Scan()
		if err := scanner.Err(); err != nil {
			return nil, err
		}
		if input.N == 0 {
			return nil, errors.New("provider response too large")
		}
		if !eof {
			line = scanner.Text()
		}
		raw := C.zentrale_stream_line(stream, string(protocol), line, C.bool(eof))
		if raw == nil {
			if eof {
				return nil, errStreamInterrupted
			}
			continue
		}
		defer C.zentrale_free(raw)
		var reply struct {
			Interrupted     bool
			Error, Reason   string
			Result, Failure map[string]any
		}
		if err := json.Unmarshal([]byte(C.GoString(raw)), &reply); err != nil {
			return nil, err
		}
		switch {
		case reply.Interrupted:
			return nil, errStreamInterrupted
		case reply.Error != "":
			return nil, errors.New(reply.Error)
		case reply.Failure != nil:
			return nil, responseFailure(reply.Failure)
		case reply.Reason != "":
			failure := &ResponseError{Reason: reply.Reason}
			if IsOutputLimitError(failure) {
				readUsage(&failure.usage, reply.Result, protocol)
			}
			return nil, failure
		}
		return reply.Result, nil
	}
}
