package agent

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

func TestMain(m *testing.M) {
	if len(os.Args) == 3 && os.Args[1] == "codex-exec-relay" {
		if err := codexproxy.ConnectRelay(os.Args[2], os.Stdin, os.Stdout); err != nil {
			os.Exit(1)
		}
		os.Exit(0)
	}
	os.Exit(m.Run())
}

func TestCodexRecoveryBackoff(t *testing.T) {
	const stopped = "the Fedora MicroVM connection was interrupted; its disk is retained\n" +
		`ZENTRALE_VM_INVOCATION_INTERRUPTED {"reason": "supervisor_stopped"}`
	const replaced = `ZENTRALE_VM_INVOCATION_INTERRUPTED {"reason":"generation_replaced"}`
	command := func(code int, stderr string) error {
		return &remote.CommandError{Cause: &remote.DaemonExitError{Code: code}, Output: stderr}
	}
	quick := []time.Duration{0, time.Second, 2 * time.Second}
	extended := []time.Duration{0, 5 * time.Second, 10 * time.Second, 30 * time.Second, 90 * time.Second, 300 * time.Second}
	for _, test := range []struct {
		name   string
		err    error
		delays []time.Duration
	}{
		{"supervisor stopped", &codexExecutorExit{cause: command(77, stopped)}, extended},
		{"generation replaced", &codexExecutorExit{cause: command(77, replaced)}, extended},
		{"daemon diagnostic", &codexExecutorExit{cause: &remote.DaemonExitError{Code: 77, Diagnostic: stopped}}, extended},
		{"typed interruption", &remote.VMInvocationInterrupted{Reason: "generation_replaced"}, extended},
		{"no marker", &codexExecutorExit{cause: command(77, "connection interrupted")}, quick},
		{"wrong exit code", &codexExecutorExit{cause: command(1, stopped)}, quick},
		{"unknown reason", &codexExecutorExit{cause: command(77, `ZENTRALE_VM_INVOCATION_INTERRUPTED {"reason":"unknown"}`)}, quick},
		{"app server closed", codexproxy.ErrAppServerClosed, quick},
		{"worker restarting", codexproxy.ErrWorkerUnavailable, extended},
		{"ordinary command", command(77, stopped), nil},
		{"CPU budget", &codexExecutorExit{cause: command(80, "ZENTRALE_VM_CPU_LIMIT stopped before CPU limit")}, nil},
		{"ordinary exit 80", &codexExecutorExit{cause: command(80, "other error")}, quick},
		{"missing executor", &codexExecutorExit{cause: command(127, stopped)}, nil},
		{"permission denied", &codexExecutorExit{cause: command(126, stopped)}, nil},
		{"policy rejection", errors.Join(codexproxy.ErrAppServerClosed, &providers.ResponseError{Code: "cyber_policy"}), nil},
		{"untrusted host", &codexExecutorExit{cause: &remote.HostKeyError{}}, nil},
		{"cancelled", context.Canceled, nil},
	} {
		t.Run(test.name, func(t *testing.T) {
			if recoverableCodexFailure(test.err) != (test.delays != nil) {
				t.Fatalf("incorrect recovery decision for %v", test.err)
			}
			if test.delays == nil {
				return
			}
			var recovery codexRecovery
			for i, want := range test.delays {
				if delay, ok := recovery.next(test.err); !ok || delay != want {
					t.Fatalf("retry %d: got (%v, %v), want %v", i+1, delay, ok, want)
				}
			}
			if _, retry := recovery.next(test.err); retry {
				t.Fatal("retry limit exceeded")
			}
		})
	}
}

func TestCodexRecoverySharesBudgetUntilWorkspaceIsStable(t *testing.T) {
	var recovery codexRecovery
	for range 3 {
		recovery.next(codexproxy.ErrAppServerClosed)
	}
	exit := &codexExecutorExit{cause: &remote.VMInvocationInterrupted{Reason: "supervisor_stopped"}}
	exit.uptime = 5*time.Minute - time.Second
	if delay, ok := recovery.next(exit); !ok || delay != 30*time.Second {
		t.Fatalf("switching errors reset the backoff: %v, %v", delay, ok)
	}
	if _, ok := recovery.next(codexproxy.ErrAppServerClosed); ok {
		t.Fatal("an ordinary exit used an extra VM retry")
	}
	exit.uptime = 5 * time.Minute
	if delay, ok := recovery.next(exit); !ok || delay != 0 {
		t.Fatalf("a new outage inherited previous failures: %v, %v", delay, ok)
	}
}

func TestCodexResumesProjectAfterExecutorExit(t *testing.T) {
	t.Run("recovers after one interruption", func(t *testing.T) {
		testCodexExecutorRecovery(t, executorRecoveryCase{interruptions: 1, vmInterrupted: true})
	})
	t.Run("recovers after four confirmed VM interruptions", func(t *testing.T) {
		testCodexExecutorRecovery(t, executorRecoveryCase{interruptions: 4, vmInterrupted: true})
	})
	t.Run("stop cancels the retry wait", func(t *testing.T) {
		testCodexExecutorRecovery(t, executorRecoveryCase{interruptions: 2, vmInterrupted: true, stopDuringWait: true})
	})
	t.Run("recovers after the App Server exits", func(t *testing.T) {
		testCodexExecutorRecovery(t, executorRecoveryCase{interruptions: 1, dropAppServer: true})
	})
	t.Run("exit 77 alone exhausts the ordinary retry limit", func(t *testing.T) {
		testCodexExecutorRecovery(t, executorRecoveryCase{interruptions: 4})
	})
	t.Run("recovers again after a completed goal turn", func(t *testing.T) {
		testCodexExecutorRecovery(t, executorRecoveryCase{interruptions: 3, followGoal: true})
	})
}

func TestCodexResumesShortChatAfterAppServerExit(t *testing.T) {
	testCodexExecutorRecovery(t, executorRecoveryCase{interruptions: 1, dropAppServer: true, shortChat: true})
}

type executorRecoveryCase struct {
	shortChat      bool
	interruptions  int32
	vmInterrupted  bool
	stopDuringWait bool
	followGoal     bool
	dropAppServer  bool
}

func testCodexExecutorRecovery(t *testing.T, test executorRecoveryCase) {
	t.Helper()
	initialInterruptions := test.interruptions
	binary, err := exec.LookPath("codex")
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("ZENTRALE_CODEX_GUEST_BINARY", binary)
	pidFile := ""
	if test.dropAppServer {
		dir := t.TempDir()
		pidFile = filepath.Join(dir, "app-server.pid")
		wrapper := filepath.Join(dir, "codex")
		script := "#!/bin/sh\nif [ \"$1\" = app-server ]; then printf '%s\\n' \"$$\" > " +
			remote.Quote(pidFile) + "; fi\nexec " + remote.Quote(binary) + " \"$@\"\n"
		if err := os.WriteFile(wrapper, []byte(script), 0700); err != nil {
			t.Fatal(err)
		}
		t.Setenv("ZENTRALE_CODEX_BINARY", wrapper)
	}
	guestHome := t.TempDir()
	dropExecutor := make(chan struct{})
	var executions, requests atomic.Int32
	shell := shellPeerHandler("/bin/sh", os.Environ())
	engine, record, _ := vmExecutionTestEngine(t, nil, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		if strings.Contains(command, "guest dispatcher is unresponsive") {
			_, _ = io.Copy(io.Discard, input)
			fmt.Fprintln(stdout, strings.Repeat("a", 64))
			return 0
		}
		if !strings.Contains(command, "<zentrale-microvm>") {
			return shell(command, input, stdout, stderr)
		}
		command = strings.ReplaceAll(command, `'"'"'`, `'`)
		switch {
		case strings.Contains(command, " 'stage'"):
			var request struct{ Execution struct{ Command string } }
			if err := json.NewDecoder(input).Decode(&request); err != nil {
				t.Error(err)
				return 1
			}
			invocation := int32(1)
			if strings.Contains(request.Execution.Command, "exec-server --listen stdio") {
				invocation = executions.Load() + 2
			}
			fmt.Fprintf(stdout, "/tmp/test-vm/session/requests/%032x\n", invocation)
		case strings.Contains(command, " 'ensure'"), strings.Contains(command, " 'select'"):
			fmt.Fprintln(stdout, "microvm")
		case strings.Contains(command, " 'prepare'"), strings.Contains(command, " 'info'"):
			_, _ = io.Copy(io.Discard, input)
			fmt.Fprintln(stdout, `{"os":"fedora","version":"45","bootId":"11111111-2222-3333-4444-555555555555"}`)
		case strings.Contains(command, " 'run'") && strings.Contains(command, "/00000000000000000000000000000001"):
			_, _ = io.Copy(io.Discard, input)
		case strings.Contains(command, " 'run'"):
			ctx, cancel := context.WithCancel(t.Context())
			defer cancel()
			executions.Add(1)
			go func() {
				select {
				case <-dropExecutor:
					cancel()
				case <-ctx.Done():
				}
			}()
			executor := exec.CommandContext(ctx, binary, "exec-server", "--listen", "stdio")
			executor.Dir = guestHome
			executor.Env = []string{"PATH=" + os.Getenv("PATH"), "HOME=" + guestHome, "CODEX_HOME=" + guestHome}
			executor.Stdout, executor.Stderr = stdout, stderr
			stdin, err := executor.StdinPipe()
			if err != nil {
				t.Error(err)
				return 1
			}
			if err := executor.Start(); err != nil {
				t.Error(err)
				return 1
			}
			go func() {
				defer stdin.Close()
				_, _ = io.Copy(stdin, input)
			}()
			if err := executor.Wait(); err != nil {
				if ctx.Err() != nil {
					if test.vmInterrupted {
						fmt.Fprintln(stderr, "the Fedora MicroVM connection was interrupted; its disk is retained")
						fmt.Fprintln(stderr, `ZENTRALE_VM_INVOCATION_INTERRUPTED {"reason":"supervisor_stopped"}`)
					}
					return 77
				}
				t.Error(err)
				return 1
			}
		case strings.Contains(command, " 'stop'"):
			// The production VM lifecycle may stop an unused VM after a run.
		default:
			t.Error("unexpected managed VM operation")
			return 1
		}
		return 0
	})
	if test.shortChat {
		record = createTestShortChat(t, engine, addTestChatUser(t, engine, "recover-short-chat"))
	}
	const prompt = "Continue the fixture project."
	const answer = "Recovered and finished the fixture."
	const progress = "The first stage is done."
	var firstThread atomic.Value
	useCodexTestProvider(t, engine, providerFunction(func(ctx context.Context, request providers.Request) (providers.Result, error) {
		thread, err := engine.Store.CodexThread(record.ID)
		if err != nil {
			t.Error(err)
			return providers.Result{}, err
		}
		step := requests.Add(1)
		if step > initialInterruptions+6 {
			return providers.Result{}, fmt.Errorf("unexpected fixture request %d", step)
		}
		if step == 1 {
			firstThread.Store(thread.ThreadID)
		} else if thread.ThreadID != firstThread.Load() {
			t.Error("recovery created a new Codex thread")
		}
		interrupt := step <= initialInterruptions || test.followGoal && step >= initialInterruptions+3
		if step > 1 && (!test.followGoal || step == initialInterruptions+1) {
			last := request.Messages[len(request.Messages)-1].Content
			if !strings.Contains(last, "[Zentrale continuation]") || !strings.Contains(last, prompt) {
				t.Errorf("request %d lost the interrupted work's context", step)
			}
		}
		if interrupt {
			if test.dropAppServer {
				if err := killCodexTestAppServer(pidFile); err != nil {
					t.Error(err)
					return providers.Result{}, err
				}
			} else {
				select {
				case dropExecutor <- struct{}{}:
				case <-ctx.Done():
				}
			}
			<-ctx.Done()
			return providers.Result{}, ctx.Err()
		}
		if test.followGoal {
			if step == initialInterruptions+1 {
				return responseCalls(providers.Call{
					ID: "start-fixture-goal", Name: "create_goal", Arguments: map[string]any{"objective": "Finish the fixture."},
				}), nil
			}
			return providers.Result{Text: progress}, nil
		}
		return providers.Result{Text: answer}, nil
	}))
	events, unsubscribe := engine.Subscribe()
	defer unsubscribe()
	if err := engine.Prompt(record.ID, prompt); err != nil {
		t.Fatal(err)
	}
	wantStatus, wantExecutions, wantRequests := "idle", initialInterruptions+1, initialInterruptions+1
	wantMessages := []string{prompt, answer}
	exhausted := (initialInterruptions == 4 && !test.vmInterrupted) || test.followGoal
	if exhausted {
		wantStatus = "error"
		wantExecutions, wantRequests = 4, 4
		wantMessages = []string{prompt}
	}
	if test.followGoal {
		wantExecutions, wantRequests = initialInterruptions+4, initialInterruptions+6
		wantMessages = append(wantMessages, progress)
	}
	// Each restart launches a real App Server. Wait for the retry delay to
	// finish before starting waitForAgent's separate 30-second hang guard.
	waitForPhase := func(phase string) {
		t.Helper()
		timeout := time.NewTimer(time.Minute)
		defer timeout.Stop()
		for {
			select {
			case event, open := <-events:
				if !open {
					t.Fatal("event stream closed before recovery")
				}
				if event.AgentID == record.ID && event.Type == "agent_run" && strings.Contains(event.Data, `"phase":"`+phase+`"`) {
					return
				}
			case <-timeout.C:
				t.Fatalf("missing phase %s, last state: %+v", phase, engine.RunState(record.ID))
			}
		}
	}
	for range wantExecutions - 1 {
		waitForPhase("recovering_sandbox")
	}
	if test.shortChat {
		wantExecutions = 0
	}
	if test.stopDuringWait {
		if err := engine.Stop(record.ID); err != nil {
			t.Fatal(err)
		}
		wantStatus, wantExecutions, wantRequests = "stopped", initialInterruptions, initialInterruptions
		wantMessages = []string{prompt}
	} else {
		waitForPhase("preparing_environment")
	}
	if final := waitForAgent(t, engine, record.ID); final.Status != wantStatus || executions.Load() != wantExecutions || requests.Load() != wantRequests {
		t.Fatalf("unexpected recovery result: %+v, executors=%d, requests=%d", final, executions.Load(), requests.Load())
	}
	if exhausted {
		inputs, err := engine.Store.AgentInputs(record.ID)
		if err != nil || len(inputs) != 1 || !inputs[0].Continuation || inputs[0].Status != "blocked" {
			t.Fatalf("the retry action lost the interrupted work: %v, %v", inputs, err)
		}
	}
	history, err := engine.Store.MessageHistory(t.Context(), record.ID)
	var messages []string
	for _, entry := range history {
		if entry.Role == "user" || entry.Role == "assistant" {
			messages = append(messages, entry.Content)
		}
	}
	if err != nil || !slices.Equal(messages, wantMessages) {
		t.Fatalf("recovery added a duplicate or visible continuation: %v, %v", history, err)
	}
}

func killCodexTestAppServer(pidFile string) error {
	data, err := os.ReadFile(pidFile)
	if err != nil {
		return err
	}
	pid, err := strconv.Atoi(strings.TrimSpace(string(data)))
	if err != nil || pid <= 1 {
		return fmt.Errorf("invalid fixture App Server PID: %q", data)
	}
	process, err := os.FindProcess(pid)
	if err != nil {
		return err
	}
	defer process.Release()
	return process.Kill()
}
