package remote

import (
	"context"
	"errors"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

const shortChatExitMarker = "\nZENTRALE_SHORT_CHAT_EXIT "

var ErrShortChatShellTimeout = errors.New("the script exceeded the 90-second limit; inspect any partial results before running more commands")

type ShortChatShellResult struct {
	Output   string `json:"output"`
	ExitCode int    `json:"exitCode"`
}

// RunShortChatShell stages one command inside the user's MicroVM.
// The inner sandbox sees only this chat's workspace and its selected inputs.
func RunShortChatShell(ctx context.Context, connection *Connection, machine domain.Machine, scope, chat, script string, attachments io.Reader) (ShortChatShellResult, error) {
	var result ShortChatShellResult
	invocation, err := stageChat(ctx, connection, machine, scope, chat, shellOperation(attachments != nil), "", script)
	if err != nil {
		return result, err
	}
	ReportStartupPhase(ctx, "running_code")

	commandCtx, cancel := context.WithTimeout(ctx, 90*time.Second)
	defer cancel()
	output, err := runChatInvocation(commandCtx, connection, machine, invocation, attachments)
	if err != nil {
		if ctx.Err() == nil && errors.Is(commandCtx.Err(), context.DeadlineExceeded) {
			return result, ErrShortChatShellTimeout
		}
		return result, err
	}
	return readShortChatShellResult(output)
}

// InspectChat runs the trusted review helper without a network or writeable
// host mounts. It cannot create a missing chat directory or read a sibling.
func InspectChat(ctx context.Context, connection *Connection, machine domain.Machine, scope, chat, command string) (string, error) {
	invocation, err := stageChat(ctx, connection, machine, scope, chat, "inspect", command, "")
	if err != nil {
		return "", err
	}
	return runChatInvocation(ctx, connection, machine, invocation, nil)
}

func runChatInvocation(ctx context.Context, connection *Connection, machine domain.Machine, invocation string, input io.Reader) (string, error) {
	if connection.localShortChatRoot != "" {
		return runLocalMicroVM(ctx, connection, machine, "run", input, invocation)
	}
	return RunPipe(ctx, connection, runMicroVMCommand(machine, invocation), input)
}

func shellOperation(attachments bool) string {
	if attachments {
		return "attachments"
	}
	return "shell"
}

func stageChat(ctx context.Context, connection *Connection, machine domain.Machine, scope, chat, operation, helper, script string) (string, error) {
	plan, err := chatGuest(chat, operation, helper)
	if err != nil {
		return "", err
	}
	workspace, err := ShortChatWorkspacePath(connection, scope)
	if err != nil {
		return "", errors.New("invalid short-chat VM scope")
	}
	machine, err = ChatMachineFor(machine, machine.OwnerID)
	if err != nil {
		return "", err
	}
	ctx = WithInvocation(ctx, Invocation{})
	temporary := connection.ProjectTemporaryDirectory(scope)
	ReportStartupPhase(ctx, "preparing_environment")
	if err := prepareShortChatWorkspace(ctx, connection, workspace, temporary); err != nil {
		return "", err
	}
	execution := Execution{
		ProjectID: scope, Workspace: workspace, TemporaryDirectory: temporary,
		Command: plan.Command, shortChatScript: script,
		// Selected chat attachments can exceed the normal stdin mailbox.
		ProtocolIO: plan.ProtocolIO, Network: plan.Network,
	}
	ReportStartupPhase(ctx, "sandbox")
	return stageMicroVM(ctx, connection, machine, execution)
}

// Git, SSH transport and the PTY share the same directory boundary as run_code.
func StartChatProtocol(ctx context.Context, connection *Connection, machine domain.Machine, scope, chat, command string, network bool) (*Process, error) {
	operation := "git"
	if network {
		operation = "network"
	}
	invocation, err := stageChat(ctx, connection, machine, scope, chat, operation, command, "")
	if err != nil {
		return nil, err
	}
	if connection.localShortChatRoot != "" {
		return localChatProtocol(ctx, connection, machine, invocation)
	}
	return StartStreamingProcess(ctx, connection, runMicroVMCommand(machine, invocation))
}

func readShortChatShellResult(output string) (ShortChatShellResult, error) {
	index := strings.LastIndex(output, shortChatExitMarker)
	if index < 0 {
		return ShortChatShellResult{}, errors.New("the short-chat VM did not return a shell exit status")
	}
	code, err := strconv.Atoi(strings.TrimSpace(output[index+len(shortChatExitMarker):]))
	if err != nil || code < 0 || code > 255 {
		return ShortChatShellResult{}, errors.New("the short-chat VM returned an invalid shell exit status")
	}
	return ShortChatShellResult{Output: output[:index], ExitCode: code}, nil
}

func prepareShortChatWorkspace(ctx context.Context, connection *Connection, workspace, temporary string) error {
	const createPrivateWorkspace = `import os, stat, sys
path = sys.argv[1]
try:
    os.mkdir(path, 0o700)
except FileExistsError:
    pass
info = os.lstat(path)
if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.geteuid() or stat.S_IMODE(info.st_mode) != 0o700:
    raise SystemExit("short-chat workspace is not a private directory")`
	if connection.localShortChatRoot != "" {
		if err := os.MkdirAll(filepath.Dir(workspace), 0700); err != nil {
			return err
		}
		script := createPrivateWorkspace + "\n" + projectScratchScript + "\nprepare_project_scratch(Path(sys.argv[2]))"
		command := exec.CommandContext(ctx, "python3", "-I", "-c", script, workspace, temporary)
		command.Env = localVMEnvironment(connection)
		return command.Run()
	}
	prepare := PythonCommand(createPrivateWorkspace, workspace) +
		" && " + PrepareProjectScratchCommand(temporary)
	_, err := Run(ctx, connection, prepare)
	return err
}
