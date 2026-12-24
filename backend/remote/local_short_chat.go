package remote

import (
	"context"
	"errors"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/ramdir"
)

// LocalShortChatMachineID never refers to an SSH machine or a project target.
const LocalShortChatMachineID = "@zentrale"

func LocalShortChatConnection(installationID string) (*Connection, domain.Machine, error) {
	if !shortChatInstallationPattern.MatchString(installationID) {
		return nil, domain.Machine{}, errors.New("invalid local short-chat installation identity")
	}
	root := os.Getenv("ZENTRALE_SHORT_CHAT_VM_DIR")
	if root == "" {
		root = filepath.Join(os.TempDir(), "zentrale-local-short-chats")
	}
	if !filepath.IsAbs(root) {
		return nil, domain.Machine{}, errors.New("the local short-chat VM directory must be absolute")
	}

	machine := domain.Machine{ID: LocalShortChatMachineID, Name: "Zentrale", Sandbox: SandboxMicroVM}
	connection := &Connection{machineID: machine.ID, installationID: installationID, localShortChatRoot: filepath.Join(root, installationID)}
	return connection, machine, nil
}

// DisposableShortChatConnection never borrows a user's regular VM or SSH target.
// Only the installer cache (kernel, runtime and clean backing image) is shared.
func DisposableShortChatConnection(installationID string) (*Connection, domain.Machine, func(), error) {
	conn, machine, err := LocalShortChatConnection(installationID)
	if err != nil {
		return nil, machine, nil, err
	}
	return disposableConnection(conn, machine, "/zentrale-private")
}

func disposableConnection(conn *Connection, machine domain.Machine, base string) (*Connection, domain.Machine, func(), error) {
	root, err := ramdir.New(base)
	if err != nil {
		return nil, machine, nil, err
	}
	conn.privateBaseCache = filepath.Join(conn.localShortChatRoot, "runtime")
	conn.localShortChatRoot = root
	return conn, machine, func() { conn.Close(); _ = os.RemoveAll(root) }, nil
}

func localVMEnvironment(connection *Connection) []string {
	env := []string{
		"PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
		"HOME=" + connection.localShortChatRoot,
		"ZENTRALE_LOCAL_VM_ROOT=" + connection.localShortChatRoot,
	}
	if connection.privateBaseCache != "" {
		env = append(env, "TMPDIR="+connection.localShortChatRoot, "ZENTRALE_PRIVATE_BASE_CACHE="+connection.privateBaseCache)
	}
	return env
}

// No local shell transport: the host only runs the embedded trusted VM runner.
// In particular, model commands are serialized in the stage payload for the guest.
func runLocalMicroVM(ctx context.Context, connection *Connection, machine domain.Machine, action string, input io.Reader, invocation string) (string, error) {
	if (action == "run") != (invocation != "") {
		return "", errors.New("a VM run requires a staged invocation")
	}
	args := []string{"-I", "-c", microVMBootstrap(machine), action}
	if invocation != "" {
		args = append(args, invocation)
	}

	command := exec.CommandContext(ctx, "python3", args...)
	command.Env = localVMEnvironment(connection)
	output := &limitedOutput{}
	if action == "stage" || action == "prepare" {
		output.onOutput = vmStartupProgressOutput(ctx)
	}
	command.Stdin, command.Stdout, command.Stderr = input, output, output
	command.WaitDelay = 2 * time.Second
	if err := command.Run(); err != nil {
		if ctx.Err() != nil {
			return output.String(), ctx.Err()
		}
		return output.String(), commandFailure(err, output.String())
	}
	return output.String(), nil
}

// Start only the fixed VM bootstrap on the host. Protocol commands, including
// the Git client, run in the chat sandbox just as they do on a remote worker.
func localChatProtocol(ctx context.Context, connection *Connection, machine domain.Machine, invocation string) (*Process, error) {
	ctx, cancel := context.WithCancel(ctx)
	cmd := exec.CommandContext(ctx, "python3", "-I", "-c", microVMBootstrap(machine), "run", invocation)
	cmd.Env = localVMEnvironment(connection)
	reader, out := io.Pipe()
	in, writer := io.Pipe()
	process := &Process{reader: reader, writer: writer, done: make(chan struct{})}
	cmd.Stdout, cmd.Stderr = out, &process.stderr
	stdin, err := cmd.StdinPipe()
	if err == nil {
		err = cmd.Start()
	}
	if err != nil {
		cancel()
		if stdin != nil {
			_ = stdin.Close()
		}
		return nil, err
	}
	stop := context.AfterFunc(ctx, func() { _ = process.Close() })
	process.OnClose(func() { stop(); cancel() })
	go func() {
		_, err := io.Copy(stdin, in)
		_ = in.CloseWithError(err)
		_ = stdin.Close()
	}()
	go func() {
		process.exitError = cmd.Wait()
		_ = in.Close()
		_ = out.Close()
		close(process.done)
	}()
	return process, nil
}
