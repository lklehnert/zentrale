package remote

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

// Execution describes one approved remote action. Network access is never carried
// from a previous action to the next one.
type Execution struct {
	AgentID            string
	ProjectID          string
	Workspace          string
	TemporaryDirectory string

	TaskWorktreeID   string
	TaskCheckoutPath string

	Command          string
	VMCommand        string // Optional guest command. With no Command, execution requires a VM.
	Network          bool
	GuestRoot        bool
	Tooling          bool   // Trusted file harness; never supplied by a model.
	CheckWorkspace   bool   // Check the guest's workspace export before retrying a stalled checkout.
	PrepareWorkspace bool   // Prepare the host workspace and scratch in the stage request.
	shortChatScript  string // Script passed by file descriptor into the inner Bubblewrap sandbox.

	ProtocolIO       bool // Persistent stdin configured by the harness for MCP or interactive commands.
	TTY              bool
	TerminalProtocol bool   // Trusted browser terminal: bounded JSON input/resize frames.
	EditorSessionID  string // A starting editor must not wait for its own shutdown.
}

const userScopeCommand = "systemd-run --user --scope --quiet --no-ask-password -p MemoryMax=4G -p TasksMax=256"

const isolatedBubblewrapCommand = "bwrap --die-with-parent --new-session --unshare-all"

func Sandbox(
	ctx context.Context,
	connection *Connection,
	machine domain.Machine,
	execution Execution,
) (string, string, error) {
	if _, err := Workspace(execution.Workspace, ""); err != nil {
		return "", "", err
	}

	var level string
	if BuiltInMicroVMTarget(machine) {
		if err := validateSandboxConfiguration(WithMachineDefaults(machine)); err != nil {
			return "", "", err
		}
		// The built-in runner checks prerequisites and resolves GPU devices in
		// stage as well as in select/ensure. No separate SSH preflight is
		// needed when this request must run inside that VM.
		level = SandboxMicroVM
	} else {
		var err error
		level, err = sandboxLevel(ctx, connection, machine)
		if err != nil {
			return "", "", err
		}
	}
	if execution.VMCommand != "" {
		if level == SandboxMicroVM {
			execution.Command = execution.VMCommand
		} else if execution.Command == "" {
			return "", "", errors.New("this path requires a VM")
		}
	}
	if execution.TaskWorktreeID != "" {
		var err error
		execution.Command, err = taskWorktreeCommand(execution, level, BuiltInMicroVMTarget(machine))
		if err != nil {
			return "", "", err
		}
	}
	if level == SandboxMicroVM && connection != nil && execution.ProjectID != "" {
		execution.AgentID = EditorScopeID(execution.ProjectID, "")
		execution.TemporaryDirectory = connection.ProjectTemporaryDirectory(execution.ProjectID)
	}

	if execution.TTY && (level != SandboxMicroVM || machine.MicroVMCommand != "") {
		execution.Command = terminalCommandWithProtocol(execution.Command, execution.TerminalProtocol)
	}

	if level == SandboxDisabled {
		if execution.GuestRoot {
			return "", "", errors.New("guestRoot requires a managed Fedora MicroVM")
		}

		return commandWithWorkspace(execution), level, nil
	}

	switch level {
	case "microvm":
		if machine.MicroVMCommand == "" {
			wrapped, err := managedMicroVMCommand(ctx, connection, machine, execution)
			var unavailable interface{ ExitStatus() int }
			if errors.As(err, &unavailable) && unavailable.ExitStatus() == 78 {
				return "", "", err // The runner rejected prerequisites before starting a VM.
			}
			return wrapped, level, err
		}

		if execution.GuestRoot {
			return "", "", errors.New("guestRoot requires the managed Fedora MicroVM runner")
		}

		// Custom runners already map the scratch directory at its host path.
		// Only the guest shell opens the command file for execution.
		wrapped := PythonCommand(pythonArgs(customVMProgram, machine.MicroVMCommand, execution.Workspace,
			execution.TemporaryDirectory, fmt.Sprintf("--network=%t", execution.Network), commandWithWorkspace(execution)))

		return wrapped, level, nil
	case "bwrap":
		if execution.GuestRoot {
			return "", "", errors.New("guestRoot requires a managed Fedora MicroVM")
		}

		return bubblewrapCommand(execution), level, nil
	default:
		return "", "", errors.New("invalid sandbox level")
	}
}

const customVMProgram = `import os, shlex, subprocess, tempfile
runner, workspace, scratch, network, command = sys.argv[1:]
with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=scratch or workspace, prefix=".zentrale-", suffix=".sh") as script:
    script.write(command)
    script.flush()
    status = subprocess.call([runner, "--root", workspace, "--temporary-directory", scratch, network,
                              "--", "/bin/sh", "-c", "exec /bin/sh " + shlex.quote(script.name)])
sys.exit(status if status >= 0 else 128 - status)`

func sandboxLevel(ctx context.Context, connection *Connection, machine domain.Machine) (string, error) {
	// Probes must not consume the durable resource ID of the process being prepared.
	ctx = WithInvocation(ctx, Invocation{})
	if GPUEnabled(machine) || len(machine.Storage) > 0 {
		if err := validateSandboxConfiguration(WithMachineDefaults(machine)); err != nil {
			return "", err
		}

		// Explicit PCI/GPU requirements must never fall back to a host process
		// or to another sandbox after KVM, VFIO or device preparation fails.
		if _, err := Run(ctx, connection, microVMCommand("ensure", machine)); err != nil {
			return "", fmt.Errorf("prepare managed VM: %w", err)
		}

		return SandboxMicroVM, nil
	}

	if machine.Sandbox == SandboxMicroVM && machine.MicroVMCommand == "" {
		if _, err := Run(ctx, connection, microVMCommand("ensure", machine)); err != nil {
			return "", fmt.Errorf("prepare managed MicroVM: %w", err)
		}

		return SandboxMicroVM, nil
	}

	if machine.Sandbox != SandboxAutomatic {
		return machine.Sandbox, nil
	}

	// Automatic mode requires VM isolation. Missing prerequisites are an error;
	// weaker isolation must be an explicit machine configuration decision.
	probe := "if ! test -c /dev/kvm || ! test -r /dev/kvm || ! test -w /dev/kvm; then echo 'VM isolation requires accessible /dev/kvm; automatic sandbox selection cannot downgrade isolation' >&2; exit 78; fi\n"
	if machine.MicroVMCommand != "" {
		probe += "if test -x " + Quote(machine.MicroVMCommand) + "; then echo microvm; else echo 'configured VM runner is unavailable' >&2; exit 78; fi\n"
	} else {
		probe += microVMCommand("select", machine)
	}

	probeContext, cancel := context.WithTimeout(ctx, 3*time.Minute)
	defer cancel()

	output, err := Run(probeContext, connection, probe)
	if err != nil {
		return "", fmt.Errorf("detect remote sandbox: %w", err)
	}

	level := strings.TrimSpace(output)

	switch level {
	case SandboxMicroVM:
		return level, nil
	default:
		return "", fmt.Errorf("unexpected sandbox detection result: %q", level)
	}
}

// InspectSandbox uses the same selection as execution, without running a user command.
func InspectSandbox(
	ctx context.Context,
	connection *Connection,
	machine domain.Machine,
) domain.SandboxStatus {
	status, _ := InspectSandboxWithError(ctx, connection, machine)
	return status
}

// InspectSandboxWithError retains the typed transport/configuration failure for
// preparation retry decisions. SandboxStatus.Error is a display diagnostic.
func InspectSandboxWithError(
	ctx context.Context,
	connection *Connection,
	machine domain.Machine,
) (domain.SandboxStatus, error) {
	level, err := sandboxLevel(ctx, connection, machine)
	status := domain.SandboxStatus{
		MachineID: machine.ID,
		Mode:      machine.Sandbox,
		Level:     level,
		CheckedAt: time.Now().UTC(),
	}

	if err != nil {
		status.Error = err.Error()
	}

	return status, err
}

// Set up the paths for a shell on an explicitly unsandboxed machine or inside
// a custom VM runner. The built-in VM runner sets its guest paths separately.
func commandWithWorkspace(execution Execution) string {
	command := "cd " + Quote(execution.Workspace) + " && "
	if execution.TemporaryDirectory != "" {
		command += "export TMPDIR=" + Quote(execution.TemporaryDirectory) + " && "
	}

	return command + execution.Command
}

func bubblewrapCommand(execution Execution) string {
	arguments := []string{
		userScopeCommand,
		isolatedBubblewrapCommand,
	}

	if execution.Network {
		arguments = append(arguments, "--share-net")
	}

	arguments = append(arguments,
		"--ro-bind / /",
		"--tmpfs /tmp",
		"--bind "+Quote(execution.Workspace)+" "+Quote(execution.Workspace),
		"--bind "+Quote(execution.TemporaryDirectory)+" "+Quote(execution.TemporaryDirectory),
		"--proc /proc --dev /dev",
		"--chdir "+Quote(execution.Workspace),
		"--setenv TMPDIR "+Quote(execution.TemporaryDirectory),
		"--ro-bind-data 3 /tmp/zentrale-command -- /bin/sh /tmp/zentrale-command",
	)

	return withScriptInput(strings.Join(arguments, " "), "3", execution.Command)
}
