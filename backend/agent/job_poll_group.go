package agent

import (
	"context"
	"errors"
)

type jobSnapshotStatus struct {
	ID        string `json:"id"`
	MachineID string `json:"machineId,omitempty"`
	Status    string `json:"status"`
	Error     string `json:"error,omitempty"`
	Tracked   bool   `json:"tracked"`
}

func (engine *Engine) inspectJobGroup(ctx context.Context, agentID string, args map[string]any) (any, error) {
	for key := range args {
		if key != "ids" && key != "waitFor" {
			return nil, errors.New("grouped job_poll accepts only ids and waitFor")
		}
	}
	ids, err := stringsArg(args, "ids")
	if err != nil || len(ids) == 0 || len(ids) > 8 {
		return nil, errors.New("grouped job_poll needs 1–8 job IDs")
	}
	mode := stringArg(args, "waitFor")
	if _, provided := args["waitFor"]; provided && mode != "any" && mode != "all" {
		return nil, errors.New("waitFor must be any or all")
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	statuses := make([]jobSnapshotStatus, 0, len(ids))
	distinct := make(map[string]bool, len(ids))
	for _, id := range ids {
		if distinct[id] {
			return nil, errors.New("job IDs must be distinct")
		}
		distinct[id] = true
		job, running, err := engine.jobSnapshot(agentID, id)
		if err != nil {
			return nil, err
		}
		failure, _ := outputPreview(job.Error, 256)
		statuses = append(statuses, jobSnapshotStatus{
			ID: job.ID, MachineID: job.MachineID, Status: job.Status, Error: failure, Tracked: running != nil,
		})
	}
	return map[string]any{"jobs": statuses, "timedOut": false}, nil
}
