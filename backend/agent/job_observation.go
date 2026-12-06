package agent

import (
	"crypto/sha256"
	"encoding/json"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

type jobOutputKey struct {
	agent, machine string
	digest         [sha256.Size]byte
}

func jobObservationAction(message, assistant domain.Message) string {
	if message.ToolName == "harness" && message.CallID != "" {
		for _, call := range storedCalls(assistant) {
			if call.ID == message.CallID && call.Name == "harness" {
				return stringArg(call.Arguments, "action")
			}
		}
	}
	return message.ToolName
}

func jobObservationString(fields map[string]json.RawMessage, field string) string {
	var value string
	_ = json.Unmarshal(fields[field], &value)
	return value
}

// Keep job identities and pagination even when a command or log is too large
// for the model. The audit transcript still contains the original response.
func projectJobObservation(message, assistant domain.Message, budget int, readOutput toolOutputReference, seen map[jobOutputKey]string) (string, bool) {
	if message.ID == "" {
		return "", false
	}
	action := jobObservationAction(message, assistant)
	switch action {
	case "exec_command", "exec", "job_poll", "write_stdin":
	default:
		return "", false
	}

	var envelope, result map[string]json.RawMessage
	if json.Unmarshal([]byte(message.Content), &envelope) != nil ||
		json.Unmarshal(envelope["result"], &result) != nil {
		return "", false
	}
	job := result
	rawJob, nested := result["job"]
	if nested {
		job = nil
		if json.Unmarshal(rawJob, &job) != nil {
			return "", false
		}
	}
	status := jobObservationString(job, "status")
	switch status {
	case "running", "completed", "failed", "timed_out", "stopping", "interrupted", "stopped":
	default:
		return "", false
	}
	idField := "id"
	if !nested && (action == "exec_command" || action == "exec") {
		idField = "jobId" // Yielded and background launches use a flat receipt.
	}
	if jobObservationString(job, idField) == "" {
		return "", false
	}

	output := jobObservationString(job, "output")
	jobError := jobObservationString(job, "error")
	outerError := jobObservationString(envelope, "error")
	resultError := ""
	if nested {
		resultError = jobObservationString(result, "error")
	}
	fields := []struct {
		object map[string]json.RawMessage
		key    string
		value  string
	}{
		{job, "error", jobError}, {result, "error", resultError}, {envelope, "error", outerError},
	}
	changed := job["command"] != nil
	delete(job, "command")
	for index, field := range fields {
		cause, diagnostic, hasDiagnostic := strings.Cut(field.value, "\n")
		if hasDiagnostic && cause != "" && output != "" && strings.TrimPrefix(diagnostic, "[last output]\n") == strings.TrimSpace(output) {
			fields[index].value = cause
			field.object[field.key] = json.RawMessage(JSON(cause))
			changed = true
		}
	}

	// Match the output bytes rather than the whole receipt, since a fresh
	// execution has a new job ID even if it prints the same result.
	var key jobOutputKey
	eligible := seen != nil && status == "completed" && jobError == "" && resultError == "" && outerError == "" &&
		len(output) >= 1024 && message.AgentID != ""
	repeated := false
	if eligible {
		key = jobOutputKey{agent: message.AgentID, machine: jobObservationString(job, "machineId"), digest: sha256.Sum256([]byte(output))}
		if original := seen[key]; original != "" && original != message.ID {
			job["repeatedOutput"] = json.RawMessage(JSON(map[string]any{"messageId": original, "bytes": len(output)}))
			delete(job, "output")
			changed, repeated = true, true
		}
	}

	encode := func() string {
		if nested {
			result["job"] = json.RawMessage(JSON(job))
		}
		envelope["result"] = json.RawMessage(JSON(result))
		return JSON(envelope)
	}
	if len(message.Content) > budget || changed {
		envelope["readOriginal"] = json.RawMessage(JSON(readOutput(message, 0, min(4096, budget))))
		compacted := encode()
		if len(compacted) <= budget {
			if eligible && !repeated {
				seen[key] = message.ID
			}
			if len(compacted) < len(message.Content) {
				return compacted, true
			}
			return message.Content, true
		}

		// Budget the diagnostic separately so long stdout cannot crowd out
		// the exit cause. Account for the JSON escaping on each iteration.
		envelope["truncated"] = json.RawMessage("true")
		for previewBudget := budget / 2; ; previewBudget /= 2 {
			if output != "" && !repeated {
				preview, _ := outputPreview(output, previewBudget)
				job["output"] = json.RawMessage(JSON(preview))
			}
			for _, field := range fields {
				if field.value != "" {
					preview, _ := outputPreview(field.value, min(256, previewBudget))
					field.object[field.key] = json.RawMessage(JSON(preview))
				}
			}
			if content := encode(); len(content) <= budget {
				return content, true
			}
			if previewBudget == 0 {
				break
			}
		}
		return "", false
	}
	if eligible {
		seen[key] = message.ID
	}
	return message.Content, true
}
