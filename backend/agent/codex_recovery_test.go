package agent

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/providers"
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
		testCodexExecutorRecovery(t, false)
	})
	t.Run("pauses after a second interruption", func(t *testing.T) {
		testCodexExecutorRecovery(t, true)
	})
}

func testCodexExecutorRecovery(t *testing.T, repeatFailure bool) {
	t.Helper()
	binary, err := exec.LookPath("codex")
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("ZENTRALE_CODEX_GUEST_BINARY", binary)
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
			interrupt := executions.Add(1) == 1 || repeatFailure
			if interrupt {
				go func() {
					select {
					case <-dropExecutor:
						cancel()
					case <-ctx.Done():
					}
				}()
			}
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
				if interrupt && ctx.Err() != nil {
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
	firstThread := make(chan string, 1)
	useCodexTestProvider(t, engine, providerFunction(func(ctx context.Context, request providers.Request) (providers.Result, error) {
		thread, err := engine.Store.CodexThread(record.ID)
		if err != nil {
			t.Error(err)
			return providers.Result{}, err
		}
		switch requests.Add(1) {
		case 1:
			firstThread <- thread.ThreadID
			dropExecutor <- struct{}{}
			<-ctx.Done()
			return providers.Result{}, ctx.Err()
		case 2:
			if thread.ThreadID != <-firstThread {
				t.Error("recovery created a new Codex thread")
			}
		default:
			t.Error("unexpected extra model request")
		}
		last := request.Messages[len(request.Messages)-1].Content
		if !strings.Contains(last, "[Zentrale continuation]") || !strings.Contains(last, prompt) {
			t.Error("the continuation lost the interrupted work's context")
		}
		if repeatFailure {
			dropExecutor <- struct{}{}
			<-ctx.Done()
			return providers.Result{}, ctx.Err()
		}
		return providers.Result{Text: answer}, nil
	}))
	if err := engine.Prompt(record.ID, prompt); err != nil {
		t.Fatal(err)
	}
	wantStatus := "idle"
	if repeatFailure {
		wantStatus = "error"
	}
	if final := waitForAgent(t, engine, record.ID); final.Status != wantStatus || executions.Load() != 2 || requests.Load() != 2 {
		t.Fatalf("recovery did not finish in one new turn: %+v, executors=%d, requests=%d", final, executions.Load(), requests.Load())
	}
	history, err := engine.Store.MessageHistory(t.Context(), record.ID)
	if repeatFailure {
		if err != nil || len(history) != 1 || history[0].Content != prompt {
			t.Fatalf("the interrupted chat changed its visible history: %v, %v", history, err)
		}
		inputs, err := engine.Store.AgentInputs(record.ID)
		if err != nil || len(inputs) != 1 || !inputs[0].Continuation || inputs[0].Status != "blocked" {
			t.Fatalf("the retry action lost the interrupted work: %v, %v", inputs, err)
		}
		return
	}
	if err != nil || len(history) != 2 || history[0].Content != prompt || history[1].Content != answer {
		t.Fatalf("recovery added a duplicate or visible continuation: %v, %v", history, err)
	}
}
