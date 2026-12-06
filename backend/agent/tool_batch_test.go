package agent

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestInterruptedWaitSkipsOnlyUnstartedNativeAndCodeModeCalls(t *testing.T) {
	for _, mode := range []string{"native", "group", "code_mode"} {
		t.Run(mode, func(t *testing.T) {
			engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
				t.Error("a skipped command reached the independent reviewer")
				return providers.Result{}, errors.New("unexpected review")
			}))
			job := domain.Job{ID: "existing", AgentID: record.ID, Status: "running"}
			if err := engine.Store.Save("job", job.ID, record.ID, job); err != nil {
				t.Fatal(err)
			}
			wake := make(chan struct{}, 1)
			wake <- struct{}{}
			engine.mu.Lock()
			engine.jobs[job.ID] = &runningJob{job: job, done: make(chan struct{}), cancel: func() {}}
			engine.wake[record.ID] = wake
			engine.mu.Unlock()
			defer func() {
				engine.mu.Lock()
				delete(engine.jobs, job.ID)
				delete(engine.wake, record.ID)
				engine.mu.Unlock()
			}()
			wait := codeModeCall("job_poll", map[string]any{"id": job.ID, "wait_time_ms": 5000})
			if mode == "group" {
				wait = codeModeCall("job_poll", map[string]any{"ids": []string{job.ID}, "waitFor": "all", "wait_time_ms": 5000})
			}
			wait.ID = "initial-wait"
			exec := providers.Call{ID: "unstarted", Name: "exec_command", Arguments: map[string]any{"cmd": "echo unwanted", "timeout_ms": 1000}}
			if mode == "code_mode" {
				wait = providers.Call{ID: "initial-wait", Name: "code_mode", Arguments: map[string]any{
					"code": `print(await tools.job_poll({id:"existing",wait_time_ms:5000})); print(await tools.exec_command({cmd:"echo unwanted",timeout_ms:1000}));`,
				}}
			}
			if err := engine.executeCalls(t.Context(), record, []providers.Call{wait, exec}); err != nil {
				t.Fatal(err)
			}
			messages, err := engine.loadHistory(record.ID)
			if err != nil || len(messages) != 2 ||
				!(strings.Contains(messages[0].Content, "new conversation input") || strings.Contains(messages[0].Content, `"interrupted":true`)) ||
				messages[1].CallID != "unstarted" || !strings.Contains(messages[1].Content, "not started") {
				t.Fatal("receipts lost the wait or dispatched a stale call", messages, err)
			}
			if mode == "code_mode" && !strings.Contains(messages[0].Content, `"status":"not_started"`) {
				t.Fatal("code mode lost the receipt for its unstarted inner call")
			}
		})
	}
}
