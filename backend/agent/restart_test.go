package agent

import (
	"context"
	"errors"
	"io"
	"os"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

// Exercise real workspace preparation over the existing loopback SSH peer.
// The legacy testEngine peer only echoes commands and cannot produce the
// structured repository-preparation result required before inference.
func restartTestEngine(t *testing.T, provider providers.Client) (*Engine, domain.Agent) {
	t.Helper()
	engine, record, project := executionTestEngine(t, provider, shellPeerHandler("/bin/sh", os.Environ()))
	machine, err := engine.Remote.Connector.Machine(project.MachineIDs[0])
	if err != nil {
		t.Fatal(err)
	}
	machine.Sandbox = "none"
	if err := engine.Store.Save("machine", machine.ID, "", machine); err != nil {
		t.Fatal(err)
	}
	return engine, record
}

func TestShutdownCannotRegisterAnotherAgentWorker(t *testing.T) {
	engine, record := restartTestEngine(t, nil)
	engine.Close()
	engine.configMu.Lock()
	err := engine.startOrWakeAgent(record)
	engine.configMu.Unlock()
	if !errors.Is(err, context.Canceled) {
		t.Fatal("closed engine accepted a worker", err)
	}
	engine.mu.Lock()
	running := len(engine.running)
	engine.mu.Unlock()
	if running != 0 {
		t.Fatal("worker registered after shutdown", running)
	}
}

func TestRestartHonorsStopCommittedBeforeWorkerExit(t *testing.T) {
	engine, record := restartTestEngine(t, nil)
	if err := engine.Stop(record.ID); err != nil {
		t.Fatal(err)
	}
	// A killed worker may still have a running agent row even though Stop
	// returned successfully. The durable stop receipt is authoritative.
	record.Status = "running"
	if err := engine.saveAgent(record); err != nil {
		t.Fatal(err)
	}
	restarted, err := New(engine.Store, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Error("explicitly stopped work was resumed")
		return providers.Result{}, context.Canceled
	}))
	if err != nil {
		t.Fatal(err)
	}
	restarted.Remote.Connector.NativeSessionsForTests = true
	t.Cleanup(restarted.Close)
	if err := restarted.Store.Load("agent", record.ID, &record); err != nil || record.Status != "stopped" || record.Error != "" {
		t.Fatal(record, err)
	}
	if state := restarted.RunState(record.ID); state.Phase != "stopped" {
		t.Fatal(state)
	}
}

func TestResumeSavedGoalWithoutOpenInput(t *testing.T) {
	engine, record := restartTestEngine(t, nil)
	goal := domain.Goal{
		ID: NewID(), AgentID: record.ID, Status: "active", Objective: "Finish the project documentation",
	}
	if err := engine.Store.SaveResources(goalWrites(goal)); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if err := engine.ResumeInputs(record.ID); err != nil {
			t.Fatal(err)
		}
		if final := waitForAgent(t, engine, record.ID); !strings.Contains(final.Error, "requires the built-in project MicroVM") {
			t.Fatalf("resuming the goal did not reach Codex workspace preparation: %v", final)
		}
		inputs, err := engine.Store.AgentInputs(record.ID)
		if err != nil || len(inputs) != 1 || !inputs[0].Continuation || inputs[0].Status != "blocked" || !inputs[0].AwaitingCodex {
			t.Fatalf("expected one outstanding goal continuation: %v %v", inputs, err)
		}
		history, err := engine.Store.MessageHistory(t.Context(), record.ID)
		if err != nil || len(history) != 0 {
			t.Fatalf("internal continuation was visible in the transcript: %v %v", history, err)
		}
	}
}

func TestRestartContinuesInterruptedNativeChatWithoutAnotherVisibleUserMessage(t *testing.T) {
	engine, _ := testEngine(t, nil)
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "restart-short-chat"))
	started := make(chan struct{})
	var requests atomic.Int32
	const original = "Please finish the calculation for fixture 772."
	const answer = "The interrupted calculation is complete."
	useCodexTestProvider(t, engine, providerFunction(func(ctx context.Context, request providers.Request) (providers.Result, error) {
		if requests.Add(1) == 1 {
			close(started)
			<-ctx.Done()
			return providers.Result{}, ctx.Err()
		}
		if text := request.Messages[len(request.Messages)-1].Content; !strings.Contains(text, "[Zentrale continuation]") || !strings.Contains(text, original) {
			t.Errorf("unexpected restart input: %q", text)
		}
		return providers.Result{Text: answer}, nil
	}))
	if err := engine.Prompt(chat.ID, original); err != nil {
		t.Fatal(err)
	}
	select {
	case <-started:
	case <-time.After(10 * time.Second):
		t.Fatal("the first Codex turn did not start")
	}
	thread, err := engine.Store.CodexThread(chat.ID)
	if err != nil {
		t.Fatal(err)
	}
	engine.Close()
	restarted, err := New(engine.Store, nil)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(restarted.Close)
	if final := waitForAgent(t, restarted, chat.ID); final.Status != "idle" || requests.Load() != 2 {
		t.Fatalf("the interrupted chat did not resume once: %+v, requests=%d", final, requests.Load())
	}
	resumed, err := restarted.Store.CodexThread(chat.ID)
	if err != nil || resumed.ThreadID != thread.ThreadID {
		t.Fatalf("the restarted worker did not keep its Codex thread: %v, %v", resumed, err)
	}
	history, err := restarted.Store.MessageHistory(t.Context(), chat.ID)
	if err != nil || len(history) != 2 || history[0].Content != original || history[1].Content != answer {
		t.Fatalf("a restart message leaked into the transcript: %v, %v", history, err)
	}
}

func TestConnectionFromInterruptedSnapshotKeepsResumedAgentRunning(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	checking, release := make(chan struct{}), make(chan struct{})
	shell := shellPeerHandler("/bin/sh", os.Environ())
	engine, stale, project := executionTestEngine(t, nil, func(command string, input io.Reader, output, diagnostic io.Writer) int {
		if strings.Contains(command, "for required in mkdir chmod python3") {
			close(checking)
			select {
			case <-release:
			case <-ctx.Done():
				return 1
			}
		}
		return shell(command, input, output, diagnostic)
	})
	stale.Status, stale.Error = "interrupted", "service shut down"
	stale.MachineID = ""
	if err := engine.saveAgent(stale); err != nil {
		t.Fatal(err)
	}

	connected := make(chan error, 1)
	go func() {
		connection, _, _, err := engine.connect(ctx, stale)
		if connection != nil {
			connection.Close()
		}
		connected <- err
	}()
	select {
	case <-checking:
	case err := <-connected:
		t.Fatalf("connection ended before runtime check: %v", err)
	case <-ctx.Done():
		t.Fatal(ctx.Err())
	}

	resumed := stale
	resumed.Status, resumed.Error, resumed.Name = "running", "", "Resumed conversation"
	if err := engine.saveAgent(resumed); err != nil {
		t.Fatal(err)
	}

	close(release)
	if err := <-connected; err != nil {
		t.Fatal(err)
	}
	var stored domain.Agent
	if err := engine.Store.Load("agent", stale.ID, &stored); err != nil {
		t.Fatal(err)
	}
	if stored.Status != "running" || stored.Error != "" || stored.Name != resumed.Name || stored.MachineID != project.MachineIDs[0] {
		t.Fatalf("connection replaced the current agent state: %+v", stored)
	}
}
