package agent

import (
	"encoding/json"
	"reflect"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestJobObservationsKeepEvidenceWithoutRepeatingLaunchScripts(t *testing.T) {
	for _, nested := range []bool{false, true} {
		job := map[string]any{
			"id": "job", "status": "failed", "command": strings.Repeat("echo setup\n", 1000),
			"output": "actual diagnostic", "error": "exit 1", "machineId": "machine",
		}
		result := map[string]any(job)
		if nested {
			result = map[string]any{"job": job, "nextCursor": "cursor", "hasMore": true}
		}

		original := JSON(map[string]any{"result": result})
		message := domain.Message{ID: "message", Role: "tool", ToolName: "job_poll", Content: original}
		projected := modelHistory([]domain.Message{message}, 128000)[0]
		if len(projected.Content)*5 >= len(original) {
			t.Fatalf("observation did not remove repeated script: %d -> %d bytes", len(original), len(projected.Content))
		}

		for _, evidence := range []string{"actual diagnostic", "exit 1", "failed", "machine", "readOriginal", "message", "tool_output"} {
			if !strings.Contains(projected.Content, evidence) {
				t.Fatalf("lost %q in %s", evidence, projected.Content)
			}
		}

		if nested && !strings.Contains(projected.Content, "cursor") {
			t.Fatal("pagination cursor lost")
		}

		if !json.Valid([]byte(projected.Content)) || message.Content != original {
			t.Fatal("invalid projection or changed original")
		}
	}
}

func TestObservationProjectionDoesNotRewriteApplicationData(t *testing.T) {
	content := JSON(map[string]any{"result": map[string]any{
		"id": "document", "status": "draft", "command": strings.Repeat("example ", 300),
	}})
	for _, name := range []string{"read_file", "exec", "github", "code_mode"} {
		message := domain.Message{ID: "message", Role: "tool", ToolName: name, Content: content}
		if actual := modelHistory([]domain.Message{message}, 128000)[0].Content; actual != content {
			t.Fatalf("%s application data changed", name)
		}
	}
}

func TestCommandProjectionFitsDiagnosticAndJobMetadataInBudget(t *testing.T) {
	output := "start\n" + strings.Repeat("界\\\n", 1200) + "\nactual diagnostic"
	receipt := JSON(map[string]any{"result": map[string]any{
		"job": map[string]any{
			"id": "active-job", "status": "failed", "command": strings.Repeat("echo setup\n", 1000),
			"output": output, "error": "exit 1\n" + output, "machineId": "machine",
		},
		"nextCursor": "next-page", "tailCursor": "tail-page", "hasMore": true,
	}})
	for _, name := range []string{"exec_command", "harness"} {
		t.Run(name, func(t *testing.T) {
			call := responseCalls(providers.Call{ID: "call", Name: name, Arguments: map[string]any{"action": "exec"}})
			history := []domain.Message{
				{Role: "assistant", Wire: call.Wire},
				{Role: "tool", ID: "receipt", CallID: "call", ToolName: name, Content: receipt},
			}
			for _, budget := range []int{1024, 16000} {
				view := modelHistoryWithToolBudget(history, budget, ownToolOutputReference, true)[1].Content
				var projected struct {
					Truncated bool
					Result    struct {
						Job        domain.Job
						NextCursor string
						TailCursor string
						HasMore    bool
					}
				}
				if len(view) > budget || json.Unmarshal([]byte(view), &projected) != nil {
					t.Fatalf("invalid or oversized %d-byte projection", len(view))
				}
				job := projected.Result.Job
				if job.ID != "active-job" || job.Status != "failed" || job.Error != "exit 1" ||
					job.Command != "" || !strings.HasSuffix(job.Output, "actual diagnostic") ||
					projected.Result.NextCursor != "next-page" || projected.Result.TailCursor != "tail-page" ||
					!projected.Result.HasMore || projected.Truncated != (budget == 1024) ||
					!strings.Contains(view, `"readOriginal":{"action":"tool_output","arguments":{"limit":`) ||
					!strings.Contains(view, `"messageId":"receipt","offset":0`) || history[1].Content != receipt {
					t.Fatalf("lost failure, continuation or original receipt in %d-byte budget: %s", budget, view)
				}
			}
		})
	}
}

func TestRepeatedCommandOutputKeepsNewReceiptAndWindowPrefix(t *testing.T) {
	output := strings.Repeat("verification succeeded\n", 150)
	newReceipt := func(id, status, machine string) domain.Message {
		return domain.Message{ID: id, AgentID: "agent", Role: "tool", ToolName: "exec_command",
			Content: JSON(map[string]any{"result": map[string]any{
				"job":        domain.Job{ID: "job-" + id, Status: status, Output: output, MachineID: machine},
				"nextCursor": "next-" + id,
			}}),
		}
	}
	history := []domain.Message{
		newReceipt("first", "completed", "machine"),
		newReceipt("second", "completed", "machine"),
		newReceipt("third", "failed", "machine"),
		newReceipt("fourth", "completed", "other-machine"),
	}
	view := modelHistory(history, 128000)
	if !reflect.DeepEqual(view[:1], modelHistory(history[:1], 128000)) {
		t.Fatal("appending an observation rewrote the cached prefix")
	}
	for _, want := range []string{`"repeatedOutput":{`, `"messageId":"first"`, `"id":"job-second"`, `"status":"completed"`, `"nextCursor":"next-second"`, `"messageId":"second","offset":0`} {
		if !strings.Contains(view[1].Content, want) {
			t.Fatalf("new receipt or original reference lost %s in %s", want, view[1].Content)
		}
	}
	if strings.Contains(view[1].Content, "verification succeeded") || !strings.Contains(view[2].Content, "verification succeeded") ||
		!strings.Contains(view[3].Content, "verification succeeded") || !strings.Contains(modelHistory(history[1:], 128000)[0].Content, "verification succeeded") {
		t.Fatal("projection retained redundant output or removed evidence without an earlier matching result")
	}
	if truncated := modelHistoryWithToolBudget(history[:2], 1024, ownToolOutputReference, true)[1].Content; strings.Contains(truncated, "repeatedOutput") {
		t.Fatal("the complete output was used as a reference even though it only appeared as a preview")
	}
}

func TestYieldedCommandProjectionKeepsSessionAndCursors(t *testing.T) {
	receipt := JSON(map[string]any{"result": map[string]any{
		"jobId": "running-job", "status": "running", "output": strings.Repeat("starting...\n", 250),
		"nextCursor": "next-page", "interactive": true,
	}})
	history := []domain.Message{{Role: "tool", ID: "receipt", ToolName: "exec_command", Content: receipt}}
	projected := modelHistoryWithToolBudget(history, 1024, ownToolOutputReference, true)[0].Content
	for _, field := range []string{`"jobId":"running-job"`, `"status":"running"`, `"nextCursor":"next-page"`, `"interactive":true`, `"truncated":true`} {
		if !strings.Contains(projected, field) {
			t.Fatalf("lost %s from running job: %s", field, projected)
		}
	}
}

func BenchmarkJobObservationProjection(b *testing.B) {
	original := JSON(map[string]any{"result": map[string]any{
		"job": map[string]any{
			"id": "job", "status": "completed", "command": strings.Repeat("echo setup\n", 1000),
			"output": "acceptance: PASS", "machineId": "machine",
		},
		"nextCursor": "cursor", "hasMore": false,
	}})
	message := domain.Message{ID: "message", Role: "tool", ToolName: "exec_command", Content: original}
	projected := modelHistory([]domain.Message{message}, 128000)[0].Content

	b.ReportAllocs()
	b.ResetTimer()

	for b.Loop() {
		result := modelHistory([]domain.Message{message}, 128000)
		if !strings.Contains(result[0].Content, "acceptance: PASS") {
			b.Fatal("lost verification evidence")
		}
	}

	b.ReportMetric(float64(len(original)), "original-B")
	b.ReportMetric(float64(len(projected)), "projected-B")
	b.ReportMetric(100*(1-float64(len(projected))/float64(len(original))), "saved-%")
}
