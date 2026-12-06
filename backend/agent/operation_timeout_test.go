package agent

import (
	"context"
	"errors"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestFileOperationDeadlineCancelsConnectionWait(t *testing.T) {
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Error("a stalled pre-approval read must not invoke the provider")
		return providers.Result{}, nil
	}))
	entry := engine.connectionEntry(record.ID)
	entry.mutex.Lock()
	defer entry.mutex.Unlock()
	for _, action := range []string{"read_file", "apply_patch"} {
		t.Run(action, func(t *testing.T) {
			ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
			defer cancel()
			done := make(chan error, 1)
			go func() {
				_, err := engine.file(ctx, record, action, map[string]any{"path": "file.txt"})
				done <- err
			}()
			select {
			case err := <-done:
				if !errors.Is(err, context.DeadlineExceeded) || !strings.Contains(err.Error(), action+" timed out during environment connection") {
					t.Fatalf("missing bounded, phase-specific failure: %v", err)
				}
			case <-time.After(2 * time.Second):
				t.Fatal("file deadline did not interrupt the connection-state wait")
			}
		})
	}
}

func TestApprovalDeadlineReleasesGateAndRejectsLateDecision(t *testing.T) {
	var calls atomic.Int32
	engine, record := testEngine(t, providerFunction(func(ctx context.Context, _ providers.Request) (providers.Result, error) {
		deadline, ok := ctx.Deadline()
		if !ok || time.Until(deadline) > approvalTimeout {
			t.Error("review model received no overall review deadline")
		}
		if calls.Add(1) == 1 {
			<-ctx.Done()
			// Even a provider returning an apparently valid late result must
			// not authorize or execute the reviewed action.
		}
		return providers.Result{Text: `{"allowed":true,"blanket":false}`, UsageKnown: true}, nil
	}))
	request := interaction{Action: "write_file", Arguments: map[string]any{"path": "file.txt", "content": "text"}}
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	if _, err := engine.approve(ctx, record, request); !errors.Is(err, context.DeadlineExceeded) || !strings.Contains(err.Error(), "auto-approval timed out during review model") {
		t.Fatalf("late review did not fail closed: %v", err)
	}
	rows, err := engine.Store.List("approval", &record.ID, 100, 0)
	if err != nil || len(rows) != 0 {
		t.Fatalf("expired review recorded authorization: %v, %v", rows, err)
	}
	if _, err := engine.approve(context.Background(), record, request); err != nil {
		t.Fatalf("expired review retained the family gate: %v", err)
	}
	rows, err = engine.Store.List("approval", &record.ID, 100, 0)
	if err != nil || len(rows) != 1 || rows[0]["allowed"] != true {
		t.Fatalf("subsequent review did not recover: %v, %v", rows, err)
	}
}

func TestApprovalModelSwitchReviewsCurrentActionWithoutSummarizingHistory(t *testing.T) {
	calls := 0
	engine, record := testEngine(t, providerFunction(func(ctx context.Context, request providers.Request) (providers.Result, error) {
		calls++
		if request.System != approverInstructions || request.Model.ID != "new-reviewer" {
			t.Fatalf("expected the new model to review the action directly, model: %s", request.Model.ID)
		}
		if _, ok := ctx.Deadline(); !ok {
			t.Fatal("switched reviewer received no review deadline")
		}
		view := JSON(request.Messages)
		if strings.Contains(view, "oldest review group") || strings.Contains(view, "previous-provider-review") ||
			!strings.Contains(view, "Do not modify the checkpoint.") || !strings.Contains(view, "requested-file.txt") {
			t.Fatal("changed reviewer lost current instructions or received incompatible history")
		}
		if calls == 1 {
			return responseCalls(providers.Call{ID: "inspect-notes", Name: "inspect", Arguments: map[string]any{"action": "note_list", "arguments": `{}`}}), nil
		}
		if !strings.Contains(view, `"callId":"inspect-notes"`) {
			t.Fatal("the changed reviewer's inspection result was not replayed with its native call")
		}
		return providers.Result{Text: `{"allowed":true}`, UsageKnown: true}, nil
	}))
	ctx := t.Context()
	approver, err := engine.familyApprover(record)
	if err != nil {
		t.Fatal(err)
	}
	instruction := domain.Message{ID: "restriction", AgentID: record.ID, Role: "user", Content: "Do not modify the checkpoint."}
	if err := engine.Store.Save("instruction", instruction.ID, record.ProjectID, instructionRecord(record, instruction)); err != nil {
		t.Fatal(err)
	}
	previous, err := engine.inferenceConfiguration(ctx, approver)
	if err != nil {
		t.Fatal(err)
	}
	if _, _, err := engine.prepareContext(ctx, approver, previous, false); err != nil {
		t.Fatal(err)
	}
	const earlierReviews = 18
	for index := range earlierReviews {
		action := "prior review"
		if index == 0 {
			action = "oldest review group"
		}
		event := JSON(map[string]any{"mainAgentId": record.ID, "action": action})
		if err := engine.appendMessage(approver.ID, "event", event, "", "", ""); err != nil {
			t.Fatal(err)
		}
		if err := engine.appendMessage(approver.ID, "assistant", `{"allowed":true}`, `{"reasoning_content":"previous-provider-review"}`, "", ""); err != nil {
			t.Fatal(err)
		}
	}

	model := domain.LanguageModel{ID: "new-reviewer", ProviderID: approver.ProviderID, ContextWindow: 128000}
	if err := engine.Store.Save("model", modelResourceID(model.ProviderID, model.ID), model.ProviderID, model); err != nil {
		t.Fatal(err)
	}
	if err := engine.SetConversationModel(record.ID, "approver", domain.ModelChoice{ProviderID: model.ProviderID, ModelID: model.ID}); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.approve(ctx, record, interaction{Action: "read_file", Arguments: map[string]any{"path": "requested-file.txt"}}); err != nil || calls != 2 {
		t.Fatalf("expected a fresh decision after the requested inspection, got %d calls: %v", calls, err)
	}
	var scope domain.InferenceScope
	if err := engine.Store.Load("inference_scope", approver.ID, &scope); err != nil || scope.WireStart != 2*earlierReviews+1 {
		t.Fatalf("review cut did not use absolute transcript positions: %+v, %v", scope, err)
	}
}

func TestApprovalQueueDeadlineDoesNotRunReview(t *testing.T) {
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Error("queued expired review called the model")
		return providers.Result{}, nil
	}))
	approver, err := engine.familyApprover(record)
	if err != nil {
		t.Fatal(err)
	}
	release, err := engine.acquireReview(context.Background(), approver.ID)
	if err != nil {
		t.Fatal(err)
	}
	defer release()
	ctx, cancel := context.WithTimeout(context.Background(), 50*time.Millisecond)
	defer cancel()
	_, err = engine.approve(ctx, record, interaction{Action: "read_file"})
	if !errors.Is(err, context.DeadlineExceeded) || !strings.Contains(err.Error(), "review queue") {
		t.Fatalf("queue did not return a bounded failure: %v", err)
	}
}

func TestApprovalQueueLeavesAFullReviewBudget(t *testing.T) {
	modelDeadline := make(chan time.Time, 1)
	engine, record := testEngine(t, providerFunction(func(ctx context.Context, _ providers.Request) (providers.Result, error) {
		deadline, _ := ctx.Deadline()
		modelDeadline <- deadline
		return providers.Result{Text: `{"allowed":true}`, UsageKnown: true}, nil
	}))
	approver, err := engine.familyApprover(record)
	if err != nil {
		t.Fatal(err)
	}
	release, err := engine.acquireReview(context.Background(), approver.ID)
	if err != nil {
		t.Fatal(err)
	}
	unlock := sync.OnceFunc(release)
	defer unlock()

	reads := engine.Store.ReadQueryCount()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	done := make(chan error, 1)
	go func() {
		_, err := engine.approve(ctx, record, interaction{Action: "write_file"})
		done <- err
	}()

	// The first store lookup is after the queue deadline has started.
	limit := time.After(5 * time.Second)
	ticker := time.NewTicker(time.Millisecond)
	defer ticker.Stop()
	for engine.Store.ReadQueryCount() == reads {
		select {
		case <-ticker.C:
		case <-limit:
			t.Fatal("review did not enter its queue")
		}
	}
	releasedAt := time.Now()
	unlock()
	select {
	case err := <-done:
		if err != nil {
			t.Fatal(err)
		}
	case <-limit:
		t.Fatal("review did not complete after the gate was released")
	}
	if deadline := <-modelDeadline; deadline.Before(releasedAt.Add(approvalTimeout)) {
		t.Fatal("queue waiting reduced the time available to review")
	}
}

func TestApprovalInspectionDeadlineIdentifiesStalledFileRead(t *testing.T) {
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		return providers.Result{UsageKnown: true, Calls: []providers.Call{{
			ID: "inspect-file", Name: "inspect", Arguments: map[string]any{
				"action": "read_file", "arguments": `{"path":"file.txt"}`,
			},
		}}}, nil
	}))
	entry := engine.connectionEntry(record.ID)
	entry.mutex.Lock()
	defer entry.mutex.Unlock()
	ctx, cancel := context.WithTimeout(context.Background(), 500*time.Millisecond)
	defer cancel()
	_, err := engine.approve(ctx, record, interaction{Action: "apply_patch"})
	if !errors.Is(err, context.DeadlineExceeded) || !strings.Contains(err.Error(), "review inspection") {
		t.Fatalf("inspection hang was not attributed to the correct phase: %v", err)
	}
}
