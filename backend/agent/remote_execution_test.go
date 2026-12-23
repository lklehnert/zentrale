package agent

import (
	"context"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync/atomic"
	"syscall"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/testssh"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

// Only test code executes a local shell. The application under test still sends
// every operation through an authenticated SSH session to this isolated peer.
func shellPeerHandler(shell string, environment []string) testssh.CommandHandler {
	return shellPeerWithContext(context.Background(), shell, environment)
}

func shellPeerWithContext(parent context.Context, shell string, environment []string) testssh.CommandHandler {
	return func(command string, stdin io.Reader, stdout, stderr io.Writer) int {
		// This is a shell fixture, not a managed-VM integration target. Do not
		// let the test host's KVM availability boot real VMs during an auto
		// probe. VM-specific fixtures intercept their runner commands first.
		if strings.Contains(command, "if test -c /dev/kvm && test -r /dev/kvm") {
			_, _ = fmt.Fprintln(stdout, "none")
			return 0
		}

		// This peer also hosts persistent stdio MCP servers across several
		// reviewed calls. Bound hung fixtures without imposing a ten-second
		// session lifetime on slower or emulated test environments.
		ctx, cancel := context.WithTimeout(parent, time.Minute)
		defer cancel()

		arguments := []string{"-c", command}

		if filepath.Base(shell) == "fish" {
			arguments = append([]string{"--no-config"}, arguments...)
		}

		process := exec.CommandContext(ctx, shell, arguments...)
		// SSH cleanup waits for all handlers. A Git helper can outlive its
		// shell and keep stdout/stderr open, blocking Cmd.Wait indefinitely.
		process.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
		process.Cancel = func() error { return syscall.Kill(-process.Process.Pid, syscall.SIGKILL) }
		process.WaitDelay = 2 * time.Second
		process.Env = environment
		process.Stdout, process.Stderr = stdout, stderr
		input, err := process.StdinPipe()
		if err != nil {
			return 1
		}

		// Match sshd: a child's exit must not wait for a still-open SSH stdin.
		go func() {
			_, _ = io.Copy(input, stdin)
			_ = input.Close()
		}()

		if err := process.Run(); err != nil {
			if status, ok := err.(*exec.ExitError); ok {
				return status.ExitCode()
			}

			_, _ = fmt.Fprintln(stderr, err)

			return 1
		}

		return 0
	}
}

func executionTestEngine(
	t *testing.T,
	provider providers.Client,
	handler testssh.CommandHandler,
) (*Engine, domain.Agent, domain.Project) {
	t.Helper()
	engine, record := testEngine(t, provider)
	server, err := testssh.StartWithCommandHandler(handler)
	if err != nil {
		t.Fatal(err)
	}

	t.Cleanup(server.Close)
	public, err := remote.DecodePublicKey(server.PublicKey)
	if err != nil {
		t.Fatal(err)
	}

	if err := engine.Store.TrustSSHKey(public); err != nil {
		t.Fatal(err)
	}

	var project domain.Project
	if err := engine.Store.Load("project", record.ProjectID, &project); err != nil {
		t.Fatal(err)
	}

	project.Directory = filepath.Join(t.TempDir(), "project 'quotes' $literal; space")

	if err := engine.Store.Save("project", project.ID, "", project); err != nil {
		t.Fatal(err)
	}

	machine, err := engine.Remote.Connector.Machine(project.MachineIDs[0])
	if err != nil {
		t.Fatal(err)
	}

	machine.Host, machine.Port, machine.Sandbox = server.Host, server.Port, "none"

	if err := engine.Store.Save("machine", machine.ID, "", machine); err != nil {
		t.Fatal(err)
	}

	return engine, record, project
}

// VM-specific tests simulate the native VM protocol rather than executing a
// host shell. Select that isolation mode explicitly in those fixtures.
func vmExecutionTestEngine(t *testing.T, provider providers.Client, handler testssh.CommandHandler) (*Engine, domain.Agent, domain.Project) {
	t.Helper()
	engine, record, project := executionTestEngine(t, provider, handler)
	machine, err := engine.Remote.Connector.Machine(project.MachineIDs[0])
	if err != nil {
		t.Fatal(err)
	}
	machine.Sandbox = remote.SandboxAutomatic
	if err := engine.Store.Save("machine", machine.ID, "", machine); err != nil {
		t.Fatal(err)
	}
	return engine, record, project
}

func TestMissingRemotePythonBlocksInferenceAndKeepsInstructionUnconsumed(t *testing.T) {
	bin := t.TempDir()

	for _, name := range []string{"mkdir", "chmod"} {
		executable, err := exec.LookPath(name)
		if err != nil {
			t.Fatal(err)
		}

		if err := os.Symlink(executable, filepath.Join(bin, name)); err != nil {
			t.Fatal(err)
		}
	}

	var calls atomic.Int32
	engine, record, _ := executionTestEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		calls.Add(1)
		return providers.Result{Text: "must not answer"}, nil
	}), shellPeerHandler("/bin/sh", []string{"PATH=" + bin}))
	if err := engine.Prompt(record.ID, "Create the quicksort project"); err != nil {
		t.Fatal(err)
	}

	final := waitForAgent(t, engine, record.ID)
	if final.Status != "error" ||
		!strings.Contains(final.Error, "Required remote command is missing from PATH: python3") {
		t.Fatal(final)
	}

	messages, historyError := engine.Store.MessageHistory(t.Context(), record.ID)
	if calls.Load() != 0 || historyError != nil || len(messages) != 1 {
		t.Fatalf(
			"unusable runtime consumed the instruction or called the provider: calls=%d messages=%v error=%v",
			calls.Load(),
			messages,
			historyError,
		)
	}
}
