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
