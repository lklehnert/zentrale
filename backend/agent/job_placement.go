package agent

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

type preparedExecution struct {
	connection       *remote.Connection
	machine          domain.Machine
	project          domain.Project
	command, sandbox string
	release          func()
}

func (engine *Engine) prepareJobExecution(
	ctx context.Context,
	record domain.Agent,
	request *executionRequest,
) (*preparedExecution, error) {
	var failures []error
	placement := vmStorageFailover{}

	for {
		connection, machine, project, release, err := engine.connectForJob(ctx, record, request)
		if err != nil {
			return nil, placement.result(errors.Join(append(failures, err)...))
		}

		prepare := func() (string, string, error) {
			if request.RequireContainers && !machine.Containers && machine.Sandbox != remote.SandboxMicroVM && machine.Sandbox != remote.SandboxAutomatic {
				return "", "", errors.New("container runtime not enabled on this machine")
			}

			identity, err := engine.ProjectCommitIdentity(project)
			if err != nil {
				return "", "", err
			}

			temporary, err := engine.temporaryDirectory(record.ID)
			if err != nil {
				return "", "", err
			}
			prepareInStage := remote.BuiltInMicroVMTarget(machine)
			if request.GuestRoot && !prepareInStage {
				return "", "", errors.New("guestRoot requires the managed Fedora MicroVM runner")
			}
			if !prepareInStage {
				if err := prepareRemoteWorkspace(ctx, connection, project.Directory, temporary); err != nil {
					return "", "", err
				}
			}

			if request.GPU {
				if err := engine.rememberMicroVM(record, machine, project, remote.SandboxMicroVM); err != nil {
					return "", "", err
				}
			}

			command := request.Command
			taskWorktreeID := record.TaskWorktreeID
			if request.GuestRoot {
				// Package installation is VM-wide and must not run worktree setup as root.
				taskWorktreeID = ""
			} else {
				command = remote.WithCommitIdentity(commandInProjectDirectory(command, request.Workdir), identity)
			}

			return engine.sandbox(ctx, connection, machine, remote.Execution{
				AgentID:            record.ID,
				ProjectID:          project.ID,
				GuestRoot:          request.GuestRoot,
				Workspace:          project.Directory,
				TaskWorktreeID:     taskWorktreeID,
				TaskCheckoutPath:   taskCheckoutPath(project),
				TemporaryDirectory: temporary,
				PrepareWorkspace:   prepareInStage,

				Command:    command,
				Network:    request.Network,
				ProtocolIO: request.Interactive,
				TTY:        request.TTY,
			})
		}

		command, sandbox, err := prepare()
		if err == nil {
			return &preparedExecution{
				connection: connection,
				machine:    machine,
				project:    project,
				release:    release,
				command:    command,
				sandbox:    sandbox,
			}, nil
		}

		connection.Close()
		release()

		if !request.GPU && request.MachineID == "" && placement.retry(ctx, machine.ID, err) {
			request.excludedMachines = placement.excluded
			continue
		}
		// No approved user command has started yet. An automatic GPU placement
		// may try another host if VFIO is held by another VM or setup fails.
		if !request.GPU || request.MachineID != "" || ctx.Err() != nil {
			return nil, placement.result(err)
		}

		if request.excludedMachines == nil {
			request.excludedMachines = map[string]bool{}
		}

		request.excludedMachines[machine.ID] = true
		failures = append(failures, fmt.Errorf("%s: %w", machine.ID, err))
	}
}

// The approved relative workdir is resolved after the sandbox selects its
// workspace. Refuse a symlink out of that workspace before the command starts.
func commandInProjectDirectory(command, workdir string) string {
	if workdir == "" || workdir == "." {
		return command
	}
	return strings.Join([]string{
		"zentrale_workdir_root=$(pwd -P && printf .) || exit 1",
		"zentrale_workdir_root=${zentrale_workdir_root%??}",
		"CDPATH= cd -P -- " + remote.Quote("./"+workdir) + " || exit 1",
		"zentrale_workdir_path=$(pwd -P && printf .) || exit 1",
		`case "${zentrale_workdir_path%??}" in
    "$zentrale_workdir_root"|"$zentrale_workdir_root/"*) ;;
    *) printf '%s\n' 'workdir resolves outside the project workspace' >&2; exit 1 ;;
esac`,
		command,
	}, "\n")
}

func (engine *Engine) connectForJob(
	ctx context.Context,
	record domain.Agent,
	request *executionRequest,
) (*remote.Connection, domain.Machine, domain.Project, func(), error) {
	noop := func() {}

	if request.MachineID == "" && !request.GPU {
		connection, machine, project, err := engine.connectWithReadinessCandidate(ctx, record, false, request.excludedMachines)
		return connection, machine, project, noop, err
	}

	var project domain.Project
	if err := engine.Store.Load("project", record.ProjectID, &project); err != nil {
		return nil, domain.Machine{}, project, noop, err
	}

	owner := "exec:" + NewID()
	release := func() { engine.Remote.Release(owner) }
	connection, machine, err := engine.Remote.ConnectForJob(ctx, project, owner, request.MachineID, request.GPU, request.excludedMachines)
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

	request.leaseOwner = owner

	return connection, machine, project, release, nil
}
