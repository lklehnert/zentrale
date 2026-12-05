package agent

import (
	"context"
	"errors"
	"reflect"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

type jobWaitTarget struct {
	job     domain.Job
	running *runningJob
}

type jobWaitStatus struct {
	ID        string `json:"id"`
	MachineID string `json:"machineId,omitempty"`
	Status    string `json:"status"`
	Error     string `json:"error,omitempty"`
	Tracked   bool   `json:"tracked"`
}

func (engine *Engine) waitForJobGroup(ctx context.Context, record domain.Agent, args map[string]any) (any, error) {
	for key := range args {
		if key != "ids" && key != "waitFor" && key != "wait_time_ms" {
			return nil, errors.New("grouped job_wait accepts only ids, waitFor and wait_time_ms")
		}
	}
	ids, err := stringsArg(args, "ids")
	if err != nil || len(ids) == 0 || len(ids) > 8 {
		return nil, errors.New("grouped job_wait needs 1–8 job IDs")
	}
	mode := stringArg(args, "waitFor")
	if _, provided := args["waitFor"]; provided && mode != "any" && mode != "all" {
		return nil, errors.New("waitFor must be any or all")
	}
	wait, err := outputInteger(args, "wait_time_ms", 30000, 1, 120000)
	if err != nil {
		return nil, err
	}

	targets := make([]jobWaitTarget, len(ids))
	distinct := make(map[string]bool, len(ids))
	for i, id := range ids {
		if distinct[id] {
			return nil, errors.New("job IDs must be distinct")
		}
		distinct[id] = true
		if err := engine.Store.Load("job", id, &targets[i].job); err != nil {
			return nil, err
		}
		if targets[i].job.AgentID != record.ID {
			return nil, errors.New("job belongs to another agent")
		}
	}
	engine.mu.Lock()
	for i, id := range ids {
		targets[i].running = engine.jobs[id]
	}
	steering := engine.wake[record.ID]
	engine.mu.Unlock()

	timer := time.NewTimer(time.Duration(wait) * time.Millisecond)
	defer timer.Stop()
	statuses := make([]jobWaitStatus, len(ids))
	channel := func(value any) reflect.SelectCase {
		return reflect.SelectCase{Dir: reflect.SelectRecv, Chan: reflect.ValueOf(value)}
	}
	timedOut := false
	for {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		wake := []reflect.SelectCase{channel(ctx.Done()), channel(steering), channel(timer.C)}
		completed, attention := 0, false
		for i, target := range targets {
			job := target.job
			done := false
			if target.running != nil {
				select {
				case <-target.running.done:
					done = true
				default:
				}
				target.running.mu.Lock()
				job = target.running.job
				target.running.mu.Unlock()
			} else if job.Status == "running" {
				// The worker can finish between loading its row and taking
				// the local snapshot. Read the committed final status again.
				if err := engine.Store.Load("job", job.ID, &job); err != nil {
					return nil, err
				}
			}
			if job.AgentID != record.ID {
				return nil, errors.New("job belongs to another agent")
			}
			failure, _ := outputPreview(job.Error, 256)
			statuses[i] = jobWaitStatus{ID: job.ID, MachineID: job.MachineID, Status: job.Status, Error: failure, Tracked: target.running != nil}
			switch {
			case job.Status == "completed":
				completed++
			case job.Status == "running" && target.running != nil && !done:
				wake = append(wake, channel(target.running.done))
			default:
				attention = true
			}
		}
		select {
		case <-steering:
			interruptToolBatchAtWait(ctx)
			return map[string]any{"jobs": statuses, "interrupted": true}, nil
		default:
		}
		ready := attention || completed == len(ids) || (mode != "all" && completed > 0)
		if ready || timedOut {
			return map[string]any{"jobs": statuses, "timedOut": timedOut && !ready}, nil
		}
		selected, _, _ := reflect.Select(wake)
		switch selected {
		case 0:
			return nil, ctx.Err()
		case 1:
			interruptToolBatchAtWait(ctx)
			return map[string]any{"jobs": statuses, "interrupted": true}, nil
		case 2:
			timedOut = true
		}
	}
}
