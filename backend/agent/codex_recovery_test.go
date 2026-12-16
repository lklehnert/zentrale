package agent

import (
	"context"
	"encoding/json"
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

func TestCodexResumesProjectAfterExecutorExit(t *testing.T) {
	t.Run("recovers after one interruption", func(t *testing.T) {
		testCodexExecutorRecovery(t, 1, false, false)
	})
	t.Run("recovers after the App Server exits", func(t *testing.T) {
		testCodexExecutorRecovery(t, 1, false, true)
	})
	t.Run("pauses after exhausting recovery", func(t *testing.T) {
		testCodexExecutorRecovery(t, 4, false, false)
	})
	t.Run("recovers again after a completed goal turn", func(t *testing.T) {
		testCodexExecutorRecovery(t, 3, true, false)
	})
}

func testCodexExecutorRecovery(t *testing.T, initialInterruptions int32, followGoal, dropAppServer bool) {
	t.Helper()
	binary, err := exec.LookPath("codex")
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("ZENTRALE_CODEX_GUEST_BINARY", binary)
	pidFile := ""
	if dropAppServer {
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
					fmt.Fprintln(stderr, `ZENTRALE_VM_INVOCATION_INTERRUPTED {"reason":"supervisor_stopped"}`)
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
		interrupt := step <= initialInterruptions || followGoal && step >= initialInterruptions+3
		if step > 1 && (!followGoal || step == initialInterruptions+1) {
			last := request.Messages[len(request.Messages)-1].Content
			if !strings.Contains(last, "[Zentrale continuation]") || !strings.Contains(last, prompt) {
				t.Errorf("request %d lost the interrupted work's context", step)
			}
		}
		if interrupt {
			if dropAppServer {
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
		if followGoal {
			if step == initialInterruptions+1 {
				return responseCalls(providers.Call{
					ID: "start-fixture-goal", Name: "create_goal", Arguments: map[string]any{"objective": "Finish the fixture."},
				}), nil
			}
			return providers.Result{Text: progress}, nil
		}
		return providers.Result{Text: answer}, nil
	}))
	if err := engine.Prompt(record.ID, prompt); err != nil {
		t.Fatal(err)
	}
	wantStatus, wantExecutions, wantRequests := "idle", int32(2), int32(2)
	wantMessages := []string{prompt, answer}
	exhausted := initialInterruptions == 4 || followGoal
	if exhausted {
		wantStatus = "error"
		wantExecutions, wantRequests = 4, 4
		wantMessages = []string{prompt}
	}
	if followGoal {
		wantExecutions, wantRequests = initialInterruptions+4, initialInterruptions+6
		wantMessages = append(wantMessages, progress)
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
