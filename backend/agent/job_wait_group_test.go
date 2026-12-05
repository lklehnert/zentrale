package agent

import (
	"context"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func TestGroupedJobWaitWaitsForOutstandingJobsAndPreservesScope(t *testing.T) {
	engine, record := testEngine(t, nil)
	first := domain.Job{ID: "job-1", AgentID: record.ID, Status: "completed", Output: "Keep stored output out of the wait"}
	second := domain.Job{ID: "job-2", AgentID: record.ID, Status: "running"}
	foreign := domain.Job{ID: "job-other", AgentID: "another-conversation", Status: "completed"}
	for _, job := range []domain.Job{first, second, foreign} {
		if err := engine.Store.Save("job", job.ID, job.AgentID, job); err != nil {
			t.Fatal(err)
		}
	}
	running := &runningJob{job: second, done: make(chan struct{}), cancel: func() {}}
	engine.mu.Lock()
	engine.jobs[second.ID] = running
	engine.mu.Unlock()
	defer func() {
		engine.mu.Lock()
		delete(engine.jobs, second.ID)
		engine.mu.Unlock()
	}()
	ids := []any{first.ID, second.ID}
	call := func(ctx context.Context, args map[string]any) (any, error) {
		return engine.dispatch(ctx, record, codeModeCall("job_wait", args))
	}
	if result, err := call(t.Context(), map[string]any{"ids": ids, "wait_time_ms": 100}); err != nil ||
		!strings.Contains(JSON(result), `"timedOut":false`) || strings.Contains(JSON(result), first.Output) {
		t.Fatal("an any-result wait lost readiness or copied full job output", result, err)
	}
	if _, err := call(t.Context(), map[string]any{"ids": []any{first.ID, foreign.ID}}); err == nil {
		t.Fatal("wait admitted a job from another conversation")
	}
	type outcome struct {
		value any
		err   error
	}
	done := make(chan outcome, 1)
	go func() {
		result, err := call(t.Context(), map[string]any{"ids": ids, "waitFor": "all", "wait_time_ms": 5000})
		done <- outcome{result, err}
	}()
	select {
	case early := <-done:
		t.Fatal("wait returned before the outstanding job", early)
	case <-time.After(25 * time.Millisecond):
	}
	running.mu.Lock()
	running.job.Status = "failed"
	running.job.Error = "The check failed"
	running.mu.Unlock()
	close(running.done)
	select {
	case result := <-done:
		if result.err != nil || !strings.Contains(JSON(result.value), "The check failed") || !strings.Contains(JSON(result.value), `"timedOut":false`) {
			t.Fatal("wait did not return the failure promptly", result)
		}
	case <-time.After(3 * time.Second):
		t.Fatal("wait missed completion of the outstanding job")
	}
}
