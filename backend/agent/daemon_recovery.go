package agent

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

type daemonJobReceipt struct {
	Generation string `json:"generation"`
	Sandbox    string `json:"sandbox"`
	Execution  struct {
		GPU         bool
		Interactive bool
	} `json:"execution"`
}

func daemonReceiptName(id string) string { return "job-runtime/" + id }

func (engine *Engine) daemonJobContext(ctx context.Context, job domain.Job, receipt daemonJobReceipt) context.Context {
	invocation := remote.Invocation{
		ID: job.ID, Generation: receipt.Generation, AttachOnly: true,
		DetachOnCancel: func() bool { return engine.ctx.Err() != nil && !engine.jobStopRequested(job) },
	}
	if receipt.Execution.Interactive {
		name := "job-input/" + job.ID
		if data, err := engine.Store.Credential(name); err == nil {
			var pending remote.PendingInput
			if json.Unmarshal(data, &pending) == nil {
				invocation.ReplayInput = &pending
				invocation.AfterInput = func() error { return engine.Store.DeleteCredential(name) }
			}
		}
	}
	return remote.WithInvocation(ctx, invocation)
}

// Register every attachment before resuming agent turns or idle VM cleanup.
// Reconciliation contacts the original host and never replays shell commands.
func (engine *Engine) recoverDaemonJobs() error {
	records, err := engine.Store.UnfinishedWork("job")
	if err != nil {
		return err
	}
	for _, record := range records {
		if stringArg(record, "status") != "running" {
			continue
		}
		var job domain.Job
		if err := engine.Store.Load("job", stringArg(record, "id"), &job); err != nil {
			return err
		}
		if engine.jobStopRequested(job) {
			if err := engine.Store.SaveResources([]datastore.ResourceWrite{jobStopWrite(job)}); err != nil {
				return err
			}
			if err := engine.Store.Patch("job", job.ID, map[string]any{"status": "stopping"}); err != nil {
				return err
			}
			continue
		}
		data, err := engine.Store.Credential(daemonReceiptName(job.ID))
		if err != nil {
			return err
		}
		var receipt daemonJobReceipt
		if err := json.Unmarshal(data, &receipt); err != nil {
			return err
		}
		var project domain.Project
		var agent domain.Agent
		if engine.Store.Load("agent", job.AgentID, &agent) == nil && engine.Store.Load("project", agent.ProjectID, &project) == nil {
			if err := engine.Remote.RestoreUsage(project, "job:"+job.ID, job.MachineID, receipt.Execution.GPU); err != nil {
				return err
			}
		}
		deadline := job.StartedAt.Add(time.Duration(job.TimeoutMS) * time.Millisecond)
		ctx, cancel := context.WithDeadline(engine.ctx, deadline)
		running := &runningJob{job: job, cancel: cancel, done: make(chan struct{}), output: &remote.OutputBuffer{}, sandbox: receipt.Sandbox}
		engine.mu.Lock()
		engine.jobs[job.ID] = running
		engine.mu.Unlock()
		engine.workers.Add(1)
		go func() {
			machine, err := engine.Remote.Connector.Machine(job.MachineID)
			var connection *remote.Connection
			if err == nil {
				connection, err = engine.Remote.Connector.Reattach(ctx, job.MachineID)
			}
			if err == nil && !connection.DaemonEnabled() {
				connection.Close()
				err = errors.New("the original daemon transport is unavailable")
			}
			if err != nil {
				cancel()
				running.mu.Lock()
				running.job.Status = "interrupted"
				running.job.Error = fmt.Sprintf("reattach original remote process: %v; command was not replayed", err)
				final := running.job
				running.mu.Unlock()
				_ = engine.Store.Save("job", job.ID, job.AgentID, final)
				close(running.done)
				engine.mu.Lock()
				delete(engine.jobs, job.ID)
				engine.mu.Unlock()
				engine.workers.Done()
				return
			}
			engine.runJob(engine.daemonJobContext(ctx, job, receipt), running, machine, connection)
		}()
	}
	return nil
}
