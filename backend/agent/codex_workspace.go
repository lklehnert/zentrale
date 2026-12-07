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

func (engine *Engine) codexWorkspace(ctx context.Context, record domain.Agent) (string, string, func(), error) {
	if record.ChatOwnerID != "" {
		return "", "", func() {}, engine.activeChatOwner(record)
	}
	if err := engine.requireConnection(ctx, record.ID); err != nil {
		return "", "", nil, err
	}
	connection, machine, project, err := engine.connect(ctx, record)
	if err != nil {
		return "", "", nil, err
	}
	cleanup := func() { connection.Close() }
	fail := func(err error) (string, string, func(), error) {
		cleanup()
		return "", "", nil, err
	}
	if !remote.BuiltInMicroVMTarget(machine) {
		return fail(errors.New("Codex project execution requires the built-in project MicroVM"))
	}
	temporary, err := engine.temporaryDirectory(record.ID)
	if err != nil {
		return fail(err)
	}
	identity, err := engine.ProjectCommitIdentity(project)
	if err != nil {
		return fail(err)
	}
	execution := remote.Execution{
		AgentID: record.ID, ProjectID: project.ID, Workspace: project.Directory,
		TemporaryDirectory: temporary,
	}
	binary, err := engine.codexGuestBinary(ctx, connection, machine, execution)
	if err != nil {
		return fail(err)
	}
	execution.VMCommand = remote.WithCommitIdentity("exec "+remote.Quote(binary)+` --disable code_mode --disable apps \
 -c analytics.enabled=false -c feedback.enabled=false -c 'otel.exporter="none"' \
 -c 'otel.trace_exporter="none"' -c 'otel.metrics_exporter="none"' exec-server --listen stdio`, identity)
	execution.ProtocolIO = true
	execution.TaskWorktreeID = record.TaskWorktreeID
	execution.TaskCheckoutPath = taskCheckoutPath(project)
	command, level, err := engine.sandbox(ctx, connection, machine, execution)
	if err != nil {
		return fail(err)
	}
	if level != remote.SandboxMicroVM {
		return fail(errors.New("the Codex executor did not resolve to a managed MicroVM"))
	}
	process, err := remote.StartProcess(ctx, connection, command)
	if err != nil {
		return fail(err)
	}
	relay, closeRelay, err := codexproxy.Relay(ctx, process)
	if err != nil {
		_ = process.Close()
		return fail(err)
	}
	cwd := remote.ManagedGuestWorkspace
	if record.TaskWorktreeID != "" {
		cwd = path.Join(cwd, remote.TaskWorktreePath(record.TaskWorktreeID))
	}
	return cwd, relay, func() {
		closeRelay()
		cleanup()
	}, nil
}

func (engine *Engine) codexGuestBinary(ctx context.Context, connection *remote.Connection, machine domain.Machine, execution remote.Execution) (string, error) {
	if binary := os.Getenv("ZENTRALE_CODEX_GUEST_BINARY"); binary != "" {
		if !path.IsAbs(binary) || path.Clean(binary) != binary || strings.ContainsRune(binary, 0) {
			return "", errors.New("ZENTRALE_CODEX_GUEST_BINARY must be an absolute guest path")
		}
		return binary, nil
	}
	binary := "/usr/local/bin/codex-" + codexproxy.Version()
	execution.VMCommand = "if test -x " + remote.Quote(binary) + "; then printf ready; fi"
	command, _, err := engine.sandbox(ctx, connection, machine, execution)
	if err != nil {
		return "", err
	}
	result, err := remote.RunPipe(ctx, connection, command, nil)
	if err != nil {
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
	command, _, err = engine.sandbox(ctx, connection, machine, execution)
	if err != nil {
		return "", err
	}
	if _, err := remote.RunPipe(ctx, connection, command, source); err != nil {
		return "", fmt.Errorf("install Codex inside project MicroVM: %w", err)
	}
	return binary, nil
}
