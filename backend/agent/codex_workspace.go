package agent

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path"
	"strings"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

type codexWorkspace struct {
	cwd, relay string
	network    bool
	executor   *remote.Process
	sshTunnel  sshTunnel
	close      func()
}

func (engine *Engine) codexWorkspace(ctx context.Context, record domain.Agent) (codexWorkspace, error) {
	if record.ChatOwnerID != "" {
		return codexWorkspace{close: func() {}}, engine.activeChatOwner(record)
	}
	if err := engine.requireConnection(ctx, record.ID); err != nil {
		return codexWorkspace{}, err
	}
	connection, machine, project, err := engine.connect(ctx, record)
	if err != nil {
		return codexWorkspace{}, err
	}
	return engine.startCodexExecutor(ctx, ctx, record, connection, machine, project, false)
}

func (engine *Engine) sideWorkspace(ctx, lifetime context.Context, record domain.Agent) (codexWorkspace, error) {
	// No executor, account disk, SSH keys, tools or network access for
	// transcript-only questions in standalone conversations.
	if record.ProjectID == "" {
		return codexWorkspace{}, engine.activeChatOwner(record)
	}
	var project domain.Project
	if err := engine.Store.Load("project", record.ProjectID, &project); err != nil {
		return codexWorkspace{}, err
	}
	machineID := workspaceMachineID(record, project)
	if machineID == "" {
		return codexWorkspace{}, nil
	}
	directory, err := engine.Remote.KnownProjectDirectory(project, machineID)
	if err != nil || directory == "" {
		return codexWorkspace{}, err
	}
	project.Directory = directory
	machine, err := engine.Remote.Connector.Machine(machineID)
	if err != nil {
		return codexWorkspace{}, err
	}
	if !remote.BuiltInMicroVMTarget(machine) {
		return codexWorkspace{}, nil
	}
	machine.StorageMounts, err = engine.Remote.KnownStorageMounts(project, machine)
	if err != nil {
		return codexWorkspace{}, err
	}
	connection, err := engine.Remote.Connector.Dial(ctx, machineID)
	if err != nil {
		return codexWorkspace{}, err
	}
	return engine.startCodexExecutor(ctx, lifetime, record, connection, machine, project, true)
}

func (engine *Engine) startCodexExecutor(ctx, lifetime context.Context, record domain.Agent, connection *remote.Connection, machine domain.Machine, project domain.Project, readOnly bool) (codexWorkspace, error) {
	cleanup := func() { connection.Close() }
	fail := func(err error) (codexWorkspace, error) {
		cleanup()
		return codexWorkspace{}, err
	}
	if !remote.BuiltInMicroVMTarget(machine) {
		return fail(errors.New("Codex project execution requires the built-in project MicroVM"))
	}
	temporary, err := engine.temporaryDirectory(record.ID)
	if err != nil {
		return fail(err)
	}
	execution := remote.Execution{
		AgentID: record.ID, ProjectID: project.ID, Workspace: project.Directory,
		TemporaryDirectory: temporary,
	}
	binary, err := engine.codexGuestBinary(ctx, connection, machine, execution, !readOnly)
	if err != nil {
		return fail(err)
	}
	executor := remote.Quote(binary) + ` --disable code_mode --disable apps --disable plugins --disable remote_plugin \
 -c analytics.enabled=false -c feedback.enabled=false -c 'otel.exporter="none"' \
 -c 'otel.trace_exporter="none"' -c 'otel.metrics_exporter="none"' exec-server --listen stdio`
	cwd := remote.ManagedGuestWorkspace
	if record.TaskWorktreeID != "" {
		cwd = path.Join(cwd, remote.TaskWorktreePath(record.TaskWorktreeID))
	}
	// The guest executes user commands. The App Server stays in its isolated worker.
	execution.Network = true
	if readOnly {
		execution.VMCommand = sideExecutorCommand(cwd, executor)
	} else {
		identity, err := engine.ProjectCommitIdentity(project)
		if err != nil {
			return fail(err)
		}
		execution.VMCommand = remote.WithCommitIdentity("exec "+executor, identity)
	}
	execution.ProtocolIO = true
	execution.TaskWorktreeID = record.TaskWorktreeID
	execution.TaskCheckoutPath = taskCheckoutPath(project)
	command, level, err := engine.sandboxWithRecovery(ctx, connection, machine, execution, !readOnly)
	if err != nil {
		return fail(err)
	}
	if level != remote.SandboxMicroVM {
		return fail(errors.New("the Codex executor did not resolve to a managed MicroVM"))
	}
	process, err := remote.StartStreamingProcess(lifetime, connection, command)
	if err != nil {
		return fail(err)
	}
	relay, closeRelay, err := codexproxy.Relay(lifetime, process)
	if err != nil {
		_ = process.Close()
		return fail(err)
	}
	workspace := codexWorkspace{cwd: cwd, relay: relay, network: execution.Network, executor: process, close: func() {
		closeRelay()
		cleanup()
	}}
	if !readOnly {
		workspace.sshTunnel = func(ctx context.Context, relayCommand string, network bool) (*remote.Process, error) {
			relay := remote.Execution{
				AgentID: record.ID, ProjectID: project.ID, Workspace: project.Directory,
				VMCommand: relayCommand, Network: network, ProtocolIO: true,
			}
			if !network {
				relay.TaskWorktreeID, relay.TaskCheckoutPath = record.TaskWorktreeID, taskCheckoutPath(project)
			}
			command, _, err := engine.sandboxWithRecovery(ctx, connection, machine, relay, false)
			if err != nil {
				return nil, err
			}
			return remote.StartStreamingProcess(ctx, connection, command)
		}
	}
	return workspace, nil
}

func sideExecutorCommand(cwd, executor string) string {
	// The native shell and file tools share the same mount and network policy.
	// Only the side executor's private temporary files may be written.
	return `exec /usr/bin/bwrap --unshare-all --share-net --unshare-user --disable-userns --die-with-parent --new-session --clearenv \
 --ro-bind /usr /usr --ro-bind /etc /etc --ro-bind-try /opt/zentrale /opt/zentrale \
 --symlink usr/bin /bin --symlink usr/sbin /sbin --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
 --dev /dev --proc /proc --tmpfs /tmp \
 --ro-bind /home/zentrale/project /home/zentrale/project --ro-bind /tmp/zentrale /tmp/zentrale \
 --ro-bind-try /mnt/zentrale-storage /mnt/zentrale-storage \
 --setenv HOME /home/zentrale --setenv SHELL /bin/bash --setenv PATH /usr/local/bin:/usr/bin:/bin \
 --setenv TMPDIR /tmp --chdir ` + remote.Quote(cwd) + " -- " + executor
}

func (engine *Engine) codexGuestBinary(ctx context.Context, connection *remote.Connection, machine domain.Machine, execution remote.Execution, allowRecovery bool) (string, error) {
	if binary := os.Getenv("ZENTRALE_CODEX_GUEST_BINARY"); binary != "" {
		if !path.IsAbs(binary) || path.Clean(binary) != binary || strings.ContainsRune(binary, 0) {
			return "", errors.New("ZENTRALE_CODEX_GUEST_BINARY must be an absolute guest path")
		}
		return binary, nil
	}
	binary := "/usr/local/bin/codex-" + codexproxy.Version()
	execution.VMCommand = "if test -x " + remote.Quote(binary) + "; then printf ready; fi"
	command, _, err := engine.sandboxWithRecovery(ctx, connection, machine, execution, allowRecovery)
	if err != nil {
		return "", err
	}
	result, err := remote.RunPipe(ctx, connection, command, nil)
	if err != nil {
		if interrupted := remote.ParseVMInvocationFailure(result, err); interrupted != nil {
			return "", interrupted
		}
		return "", err
	}
	if strings.TrimSpace(result) == "ready" {
		return binary, nil
	}
	asset := os.Getenv("ZENTRALE_CODEX_GUEST_ASSET")
	if asset == "" {
		return "", errors.New("the pinned Codex executor is unavailable in the MicroVM; configure ZENTRALE_CODEX_GUEST_ASSET")
	}
	source, err := os.Open(asset)
	if err != nil {
		return "", fmt.Errorf("open bundled Codex executor: %w", err)
	}
	defer source.Close()
	execution.GuestRoot = true
	// The ordinary command mailbox limits stdin to 16 MiB. Use the bounded
	// streaming mailbox for the trusted, version-pinned binary.
	execution.ProtocolIO = true
	execution.VMCommand = `set -eu
temporary=$(mktemp /usr/local/bin/.codex.XXXXXXXX)
trap 'rm -f -- "$temporary"' EXIT
gzip -dc > "$temporary"
chmod 0755 "$temporary"
test "$("$temporary" --version)" = ` + remote.Quote("codex-cli "+codexproxy.Version()) + `
mv -f -- "$temporary" ` + remote.Quote(binary)
	command, _, err = engine.sandboxWithRecovery(ctx, connection, machine, execution, allowRecovery)
	if err != nil {
		return "", err
	}
	if output, err := remote.RunPipe(ctx, connection, command, source); err != nil {
		if interrupted := remote.ParseVMInvocationFailure(output, err); interrupted != nil {
			return "", interrupted
		}
		return "", fmt.Errorf("install Codex inside project MicroVM: %w", err)
	}
	return binary, nil
}

func taskCheckoutPath(project domain.Project) string {
	if len(project.RepositoryCheckoutPaths) == 1 {
		return project.RepositoryCheckoutPaths[0]
	}
	return "."
}
