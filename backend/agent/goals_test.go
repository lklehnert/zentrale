package agent

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func goalVerdict(status, reason, evidence, next, blocker string) providers.Result {
	return providers.Result{
		Text: JSON(goalDecision{
			Status:   status,
			Reason:   reason,
			Evidence: evidence,
			NextStep: next,
			Blocker:  blocker,
		}),
		UsageKnown: true,
	}
}

func TestGoalReviewContextRetainsCallsWithoutProviderReplayData(t *testing.T) {
	engine, record := testEngine(t, nil)
	wire := `[{"type":"reasoning","encrypted_content":"OPAQUE_PROVIDER_REPLAY"},{"type":"function_call","call_id":"proof-call","name":"read_file","arguments":"{\"path\":\"proof.txt\"}"}]`
	if err := engine.appendMessage(record.ID, "assistant", "Inspecting evidence", wire, "", ""); err != nil {
		t.Fatal(err)
	}

	toolResult := JSON(map[string]any{"result": strings.Repeat("ACTUAL_FILE_EVIDENCE ", 400)})
	if err := engine.appendMessage(record.ID, "tool", toolResult, "", "proof-call", "read_file"); err != nil {
		t.Fatal(err)
	}

	candidate := domain.Message{ID: "candidate", Content: "Ready for review", Wire: wire}
	value, err := engine.goalReviewContext(t.Context(), record, domain.Goal{Objective: "Verify proof.txt"}, candidate)
	if err != nil {
		t.Fatal(err)
	}

	context := JSON(value)
	rows := value["recentHistory"].([]map[string]any)
	var preview struct {
		ReadMore struct {
			Action    string
			Arguments map[string]any
		}
	}
	if err := decode(rows[1]["content"].(string), &preview); err != nil || preview.ReadMore.Action != "history" {
		t.Fatalf("tool result has no readable history reference: %v", err)
	}
	page, err := engine.Inspect(t.Context(), record, preview.ReadMore.Action, preview.ReadMore.Arguments)
	if err != nil || !strings.Contains(JSON(page), "ACTUAL_FILE_EVIDENCE") {
		t.Fatalf("the reviewer could not recover the bounded tool result: %v", err)
	}
	if strings.Contains(context, "OPAQUE_PROVIDER_REPLAY") ||
		!strings.Contains(context, "proof.txt") ||
		!strings.Contains(context, "ACTUAL_FILE_EVIDENCE") {
		t.Fatal("review context lost evidence or duplicated provider replay", context)
	}
}

func TestGoalReviewBoundsEvidenceAndSendsTheCandidateOnce(t *testing.T) {
	engine, agent := testEngine(t, nil)
	for index := range 12 {
		content := JSON(map[string]any{"result": fmt.Sprint(index) + strings.Repeat(" source evidence", 360)})
		if index == 0 || index == 11 {
			// The latest receipt repeats stdout from a job outside the
			// reviewer excerpt. Its preview must stand on its own.
			content = JSON(map[string]any{"result": map[string]any{
				"job": domain.Job{ID: fmt.Sprint(index), Status: "completed", Output: strings.Repeat(" actual verification", 70)},
			}})
		}
		if err := engine.appendMessage(agent.ID, "tool", content, "", fmt.Sprint(index), "exec_command"); err != nil {
			t.Fatal(err)
		}
	}
	candidate := domain.Message{ID: "candidate-message", AgentID: agent.ID, Role: "assistant", Content: "Proposed final answer."}
	if err := engine.persistMessage(candidate, nil, nil); err != nil {
		t.Fatal(err)
	}
	view, err := engine.goalReviewContext(t.Context(), agent, domain.Goal{}, candidate)
	if err != nil {
		t.Fatal(err)
	}
	evidence := view["recentHistory"].([]map[string]any)
	if len(evidence) == 0 || len(JSON(evidence)) > goalReviewHistoryBytes || evidence[len(evidence)-1]["callId"] != "11" ||
		evidence[0]["callId"] == "0" || !strings.Contains(JSON(evidence[len(evidence)-1]), "actual verification") ||
		strings.Count(JSON(view), candidate.Content) != 1 {
		t.Fatal("goal-review projection lost recent evidence or exceeded its optional history budget")
	}
}

func TestGoalReviewLongCommandsKeepEvidenceAndOriginalAuthority(t *testing.T) {
	engine, record := testEngine(t, nil)
	original := domain.Message{ID: "original-goal-task", AgentID: record.ID, Role: "user", Content: "Verify the test result and preserve unrelated files."}
	if err := engine.persistMessage(original, nil, nil); err != nil {
		t.Fatal(err)
	}
	if err := engine.Store.Save("instruction", original.ID, record.ProjectID, instructionRecord(record, original)); err != nil {
		t.Fatal(err)
	}
	if err := engine.appendMessage(record.ID, "assistant", "Original checksum abc123", "", "", ""); err != nil {
		t.Fatal(err)
	}
	command := strings.Repeat("echo setup-line\n", 1200) + "printf verified"
	wire := responseCalls(providers.Call{ID: "verification-call", Name: "exec_command", Arguments: map[string]any{"cmd": command}}).Wire
	if err := engine.appendMessage(record.ID, "assistant", "", wire, "", ""); err != nil {
		t.Fatal(err)
	}
	if err := engine.appendMessage(record.ID, "tool", "Test verification succeeded.", "", "verification-call", "exec_command"); err != nil {
		t.Fatal(err)
	}
	job := domain.Job{ID: "verification-job", AgentID: record.ID, Status: "completed", Command: command}
	if err := engine.Store.Save("job", job.ID, record.ID, job); err != nil {
		t.Fatal(err)
	}
	goal := domain.Goal{ID: "goal", Objective: original.Content, Origin: "task", SourceInputIDs: []string{original.ID}}
	view, err := engine.goalReviewContext(t.Context(), record, goal, domain.Message{Content: "Verified."})
	if err != nil {
		t.Fatal(err)
	}
	encoded := JSON(view)
	for _, marker := range []string{"Original checksum abc123", "Test verification succeeded.", "verification-call",
		`"field":"calls"`, `"preview":true`, `"objectiveMessageId":"original-goal-task"`} {
		if !strings.Contains(encoded, marker) {
			t.Fatalf("audit lost %s", marker)
		}
	}
	if strings.Count(encoded, original.Content) != 1 || strings.Contains(encoded, "printf verified") || len(encoded) > goalReviewHistoryBytes {
		t.Fatal("audit duplicated authority or the complete command")
	}
	value, err := engine.Inspect(t.Context(), record, "job_poll", map[string]any{"id": job.ID})
	if err != nil || value.(domain.Job).Command != command {
		t.Fatal("original command cannot be inspected", err)
	}
}

func TestGoalToolsCannotReplaceOrSelfCertifyUnfinishedGoal(t *testing.T) {
	engine, record := testEngine(t, nil)
	value, err := engine.dispatch(
		context.Background(),
		record,
		providers.Call{
			Name: "create_goal",
			Arguments: map[string]any{
				"objective": "Keep the full original objective",
			},
		},
	)
	if err != nil {
		t.Fatal(err)
	}

	goal := value.(*domain.Goal)

	if _, err := engine.goalTool(record, "create_goal", map[string]any{
		"objective": "A smaller easier task",
	}); err == nil {
		t.Fatal("unfinished goal was replaced")
	}

	if _, err := engine.dispatch(
		context.Background(),
		record,
		providers.Call{
			Name: "update_goal",
			Arguments: map[string]any{
				"status": "complete",
				"reason": "I say it is done",
			},
		},
	); err != nil {
		t.Fatal(err)
	}

	current, err := engine.CurrentGoal(record.ID)
	if err != nil || current.Status != "active" || current.RequestedStatus != "complete" {
		t.Fatal("agent self-certified completion", current, err)
	}

	other, err := engine.CurrentGoal("another-agent")
	if err != nil || other != nil {
		t.Fatal("goal leaked into another conversation", other, err)
	}

	if _, err := engine.goalTool(record, "update_goal", map[string]any{"status": "active"}); err == nil {
		t.Fatal("agent resumed a goal by itself")
	}

	if err := engine.CancelGoal(record.ID, goal.ID); err != nil {
		t.Fatal(err)
	}

	if _, err := engine.goalTool(record, "create_goal", map[string]any{
		"objective": "A user-approved replacement task",
	}); err != nil {
		t.Fatal("cancellation trapped the conversation", err)
	}
}

func TestDiscardedGoalStaysStoppedAcrossNotificationsAndRestart(t *testing.T) {
	engine, record := testEngine(t, nil)
	value, err := engine.goalTool(record, "create_goal", map[string]any{
		"objective": "Discard this blocked objective",
	})
	if err != nil {
		t.Fatal(err)
	}

	goal := value.(*domain.Goal)
	record.Status, record.Error = "blocked", "Old blocker explanation"

	if err := engine.saveAgent(record); err != nil {
		t.Fatal(err)
	}

	if err := engine.Store.Save(
		"agent_input",
		"later-task",
		record.ID,
		domain.AgentInput{
			ID:        "later-task",
			AgentID:   record.ID,
			ProjectID: record.ProjectID,
			Text:      "Queued future work",
			Status:    "queued",
			Mode:      "queue",
		},
	); err != nil {
		t.Fatal(err)
	}

	if err := engine.CancelGoal(record.ID, goal.ID); err != nil {
		t.Fatal(err)
	}

	if err := engine.NotifyAgent(record.ID, "A background notification arrived"); err != nil {
		t.Fatal(err)
	}

	engine.Close()
	restarted, err := newTestEngine(engine.Store, providerFunction(func(_ context.Context, _ providers.Request) (providers.Result, error) {
		t.Error("discarded goal or its queue restarted automatically")
		return providers.Result{}, errors.New("unexpected restart")
	}))
	if err != nil {
		t.Fatal(err)
	}

	t.Cleanup(restarted.Close)
	restarted.mu.Lock()
	running := restarted.running[record.ID] != nil
	restarted.mu.Unlock()

	if running {
		t.Fatal("discarded goal has a recovery worker")
	}

	if err := restarted.Store.Load("agent", record.ID, &record); err != nil ||
		record.Status != "stopped" ||
		record.Error != "" {
		t.Fatal("discard left an obsolete blocker visible", record, err)
	}

	inputs, _ := restarted.Store.AgentInputs(record.ID)
	if len(inputs) != 1 || inputs[0].Status != "queued" {
		t.Fatal("discard lost future queued work", inputs)
	}
}
