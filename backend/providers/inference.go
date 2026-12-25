package providers

/*
#include "../agent/libzentrale_engine.h"
char *zentrale_inference(_GoString_,_GoString_,_GoString_);
void zentrale_free(char *);
*/
import "C"

import (
	"encoding/json"
	"errors"
	"io"
	"strings"

	"github.com/lklehnert/zentrale/netguard"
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

var errStreamInterrupted = netguard.ErrStreamInterrupted

func readProviderStream(body io.Reader, protocol inferenceProtocol) (map[string]any, error) {
	reply, err := netguard.ReadStream[map[string]any](body, string(protocol), maximumJSONResponseBytes, 32<<20)
	if err != nil {
		return nil, err
	}
	if reply.Failure != nil {
		return nil, responseFailure(reply.Failure)
	}
	if reply.Reason != "" {
		failure := &ResponseError{Reason: reply.Reason}
		if IsOutputLimitError(failure) {
			readUsage(&failure.usage, reply.Result, protocol)
		}
		return nil, failure
	}
	return reply.Result, nil
}
