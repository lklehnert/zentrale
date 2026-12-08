package agent

import (
	"context"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func (engine *Engine) connectForInspection(
	ctx context.Context,
	record domain.Agent,
	machineID string,
) (*remote.Connection, domain.Machine, domain.Project, func(), error) {
	noop := func() {}

	if machineID == "" {
		connection, machine, project, err := engine.connectWithReadinessCandidate(ctx, record, false, nil)
		return connection, machine, project, noop, err
	}

	var project domain.Project
	if err := engine.Store.Load("project", record.ProjectID, &project); err != nil {
		return nil, domain.Machine{}, project, noop, err
	}

	owner := "exec:" + NewID()
	release := func() { engine.Remote.Release(owner) }
	connection, machine, err := engine.Remote.ConnectForJob(ctx, project, owner, machineID, false, nil)
	if err != nil {
		release()
		return nil, machine, project, noop, err
	}

	if err = remote.CheckRuntime(ctx, connection); err == nil {
		project, err = engine.Remote.ResolveProject(ctx, connection, machine, project)
	}

	if err == nil {
		machine.StorageMounts, err = engine.Remote.PrepareStorage(ctx, connection, machine, project)
	}

	if err != nil {
		connection.Close()
		release()

		return nil, machine, project, noop, err
	}

	return connection, machine, project, release, nil
}
