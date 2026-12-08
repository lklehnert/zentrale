package agent

import (
	"context"
	"errors"
	"fmt"
	"io"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

type executionRequest struct {
	MachineID        string
	GPU              bool
	Background       bool
	leaseOwner       string
	excludedMachines map[string]bool

	Command        string
	DisplayCommand string
	Workdir        string                                       // Relative to the selected workspace.
	Input          io.Reader                                    `json:"-"`
	OpenInput      func(context.Context) (io.ReadCloser, error) `json:"-"`

	Network           bool
	RequireContainers bool
	GuestRoot         bool

	YieldTime   time.Duration
	Timeout     time.Duration
	Interactive bool
	TTY         bool
	OutputBytes int
}

func (engine *Engine) runJob(
	ctx context.Context,
	running *runningJob,
	machine domain.Machine,
	connection *remote.Connection,
	command string,
	input io.Reader,
) {
	defer engine.workers.Done()
	defer running.cancel()
	defer connection.Close()
	defer engine.Remote.Release("job:" + running.job.ID)

	monitorCompleted := make(chan struct{})
	go func(monitorContext context.Context) {
		defer close(monitorCompleted)

		engine.monitorOccupancy(monitorContext, running, machine, connection)
	}(ctx)
	lastPublished := time.Time{}
	if connection.DaemonEnabled() {
		ctx = engine.daemonJobContext(ctx, running)
	}
	output, runError := runWithJobInput(ctx, input, running.execution.OpenInput, func(input io.Reader) (string, error) {
		return remote.RunStreamingInput(ctx, connection, command, input, running.input != nil, func(output string) {
			running.mu.Lock()
			running.job.Output = output
			publish := time.Since(lastPublished) >= 500*time.Millisecond
			snapshot := running.job
			var window remote.OutputWindow

			if publish {
				lastPublished = time.Now()
				window = running.output.Window()
			}

			running.mu.Unlock()

			if publish {
				_ = engine.Store.Save("job", snapshot.ID, snapshot.AgentID, snapshot)
				_ = engine.Store.Save(
					"job_output",
					snapshot.ID,
					snapshot.AgentID,
					jobOutputCheckpoint{
						ID:      snapshot.ID,
						AgentID: snapshot.AgentID,
						Window:  window,
					},
				)

				engine.Emit("job", snapshot.AgentID, snapshot)
			}
		}, func(chunk []byte) {
			running.mu.Lock()
			_, _ = running.output.Write(chunk)
			close(running.changed)
			running.changed = make(chan struct{})
			running.mu.Unlock()
		})
	})

	commandCancelled := ctx.Err() != nil
	running.cancel()
	<-monitorCompleted
	running.mu.Lock()
	stopJob := running.job
	running.mu.Unlock()
	stopRequested := engine.jobStopRequested(stopJob)
	if engine.ctx.Err() != nil && connection.DaemonEnabled() && !stopRequested {
		return
	}
	var stopError error
	if stopRequested && connection.DaemonEnabled() {
		stopContext, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		stopError = engine.confirmDaemonStop(stopContext, running.job.ID, running.job.MachineID, connection)
		cancel()
	}
	running.mu.Lock()
	running.job.Output = output
	running.job.Status = "completed"

	if runError != nil {
		running.job.Status = "failed"
		running.job.Error = runError.Error()
		var exitStatus interface{ ExitStatus() int }
		var inputFailure *jobInputError
		connectionLost := !commandCancelled &&
			!errors.As(runError, &exitStatus) &&
			!errors.As(runError, &inputFailure)
		if connectionLost && running.terminationReason == "" {
			running.terminationReason = "remote command connection was lost"
		}

		if errors.Is(runError, context.DeadlineExceeded) {
			running.job.Status = "timed_out"
			running.job.Error = fmt.Sprintf("command timed out after %s: %v", running.execution.Timeout, runError)
		} else if running.terminationReason != "" {
			running.job.Status = "interrupted"
			running.job.Error = running.terminationReason
		} else if errors.Is(runError, context.Canceled) {
			running.job.Status = "stopped"
		}
	}

	if stopRequested && stopError != nil {
		running.job.Status = "stopping"
		running.job.Error = "stop requested; awaiting confirmation from the original remote process"
	}
	final := running.job
	window := running.output.Window()
	yielded := running.yielded
	running.mu.Unlock()
	_ = engine.Store.Save(
		"job_output",
		final.ID,
		final.AgentID,
		jobOutputCheckpoint{
			ID:      final.ID,
			AgentID: final.AgentID,
			Window:  window,
		},
	)

	_ = engine.Store.Save("job", final.ID, final.AgentID, final)
	if stopError == nil {
		_ = engine.Store.DeleteCredential(daemonReceiptName(final.ID))
		_ = engine.Store.DeleteCredential("job-input/" + final.ID)
		_ = engine.Store.Remove("job_stop", final.ID)
	}

	if yielded {
		completionError, _ := outputPreview(final.Error, 500)
		_ = engine.Store.Save("job_completion", final.ID, final.AgentID, map[string]any{
			"id":         final.ID,
			"agentId":    final.AgentID,
			"status":     final.Status,
			"error":      completionError,
			"finishedAt": time.Now().UTC(),
		})
	}

	engine.Emit("job", final.AgentID, final)
	close(running.done)
	engine.mu.Lock()
	delete(engine.jobs, final.ID)
	engine.mu.Unlock()
	engine.Remote.Release("job:" + final.ID)
	engine.scheduleVMIdleCheck(final.AgentID)

	if final.Status == "interrupted" {
		notice := fmt.Sprintf(
			"Harness event: job %s was terminated on machine %s: %s. The process was not migrated and the command was not replayed. Select an available machine and, if the task should continue, restart the process yourself using checkpoints in the shared or stable project directory. Inspect job logs before deciding how to resume.",
			final.ID,
			final.MachineID,
			final.Error,
		)

		_ = engine.NotifyAgent(final.AgentID, notice)
	}

	engine.cleanupVenvsIfIdle(final.AgentID)
}

func (engine *Engine) monitorOccupancy(
	ctx context.Context,
	running *runningJob,
	machine domain.Machine,
	connection *remote.Connection,
) {
	if !machine.SingleUser {
		return
	}

	ticker := time.NewTicker(5 * time.Second)
	defer ticker.Stop()
	previouslyOccupied := false

	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			probeContext, cancel := context.WithTimeout(ctx, 4*time.Second)
			err := remote.CheckAvailability(probeContext, connection, machine)
			cancel()

			if ctx.Err() != nil {
				return
			}
			var occupied *remote.MachineOccupiedError
			if !errors.As(err, &occupied) {
				// Only a positive occupancy check can confirm competition. The
				// job's own execution stream handles connection failures.
				previouslyOccupied = false
				continue
			}
			if !previouslyOccupied {
				previouslyOccupied = true
				continue
			}
			running.mu.Lock()
			running.terminationReason = occupied.Error()
			running.mu.Unlock()
			engine.Emit("failover", running.job.AgentID, map[string]string{
				"unavailableMachine": machine.ID,
			})
			running.cancel()
			return
		}
	}
}

func (engine *Engine) ownedJob(agentID, jobID string) (domain.Job, error) {
	var job domain.Job
	if err := engine.Store.Load("job", jobID, &job); err != nil {
		return domain.Job{}, err
	}
	if job.AgentID != agentID {
		return domain.Job{}, errors.New("job belongs to another agent")
	}
	return job, nil
}

func (engine *Engine) stopOwnedJob(agentID, jobID string) (bool, error) {
	job, err := engine.ownedJob(agentID, jobID)
	if err != nil {
		return false, err
	}

	engine.mu.Lock()
	running := engine.jobs[jobID]
	engine.mu.Unlock()

	if job.Status == "running" {
		if err := engine.Store.SaveResources([]datastore.ResourceWrite{jobStopWrite(job)}); err != nil {
			return false, err
		}
	}
	if running != nil {
		running.cancel()
	}
	return true, nil
}

func (engine *Engine) pollJob(ctx context.Context, agentRecord domain.Agent, args map[string]any, snapshot bool) (any, error) {
	if _, waits := args["wait_time_ms"]; snapshot && waits {
		return nil, errors.New("inspection job_poll does not accept wait_time_ms")
	}
	if _, grouped := args["ids"]; grouped {
		return engine.pollJobGroup(ctx, agentRecord, args)
	}
	for key := range args {
		switch key {
		case "id", "wait_time_ms", "output", "cursor", "tail", "max_output_bytes":
		default:
			return nil, fmt.Errorf("unknown job_poll option %q", key)
		}
	}
	id := stringArg(args, "id")
	if id == "" {
		return nil, errors.New("job_poll requires id or ids")
	}
	wait, err := outputInteger(args, "wait_time_ms", 0, 0, 30000)
	if err != nil {
		return nil, err
	}
	output, _ := args["output"].(bool)
	if value, provided := args["output"]; provided {
		if _, ok := value.(bool); !ok {
			return nil, errors.New("output must be a boolean")
		}
	}
	if !output {
		for _, key := range []string{"cursor", "tail", "max_output_bytes"} {
			if _, provided := args[key]; provided {
				return nil, fmt.Errorf("%s requires output=true", key)
			}
		}
	}

	job, err := engine.ownedJob(agentRecord.ID, id)
	if err != nil {
		return nil, err
	}
	engine.mu.Lock()
	running := engine.jobs[id]
	steering := engine.wake[agentRecord.ID]
	engine.mu.Unlock()

	if running != nil {
		if wait > 0 {
			timer := time.NewTimer(time.Duration(wait) * time.Millisecond)
			defer timer.Stop()
			select {
			case <-running.done:
			case <-timer.C:
			case <-steering:
				return map[string]string{"status": "interrupted", "reason": "new conversation input"}, nil
			case <-ctx.Done():
				return nil, ctx.Err()
			}
		}
		running.mu.Lock()
		job = running.job
		running.mu.Unlock()
	} else if job.Status == "running" {
		// The worker may finish between the database read and the local snapshot.
		job, err = engine.ownedJob(agentRecord.ID, id)
		if err != nil {
			return nil, err
		}
	}

	if output {
		return engine.jobOutputPage(job, args, !snapshot)
	}
	job.Output = ""
	return job, nil
}

func (engine *Engine) cleanupVenvsIfIdle(agentID string) {
	engine.mu.Lock()
	busy := engine.running[agentID] != nil

	for _, job := range engine.jobs {
		job.mu.Lock()
		busy = busy || (job.job.AgentID == agentID && job.job.Status == "running")
		job.mu.Unlock()
	}

	engine.mu.Unlock()

	if !busy {
		engine.cleanupVenvs(agentID)
	}
}

// StopJob is the single-user application's explicit user control. Agent tool
// calls to stopOwnedJob use the requesting agent as the owner.
func (engine *Engine) StopJob(jobID string) error {
	var job domain.Job
	if err := engine.Store.Load("job", jobID, &job); err != nil {
		return err
	}

	_, err := engine.stopOwnedJob(job.AgentID, jobID)

	return err
}
