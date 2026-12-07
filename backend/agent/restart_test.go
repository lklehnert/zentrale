package agent

import (
	"context"
	"errors"
	"io"
	"os"
	"strings"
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

func waitForRestartProvider(t *testing.T, engine *Engine, agentID string, started <-chan struct{}) {
	t.Helper()
	select {
	case <-started:
	case <-time.After(restartTestTimeout(t)):
		var record domain.Agent
		_ = engine.Store.Load("agent", agentID, &record)
		t.Fatalf("provider never started: %+v", record)
	}
}

func restartTestTimeout(t *testing.T) time.Duration {
	t.Helper()
	// CPU emulation is needed on hosts lacking DuckDB's required instructions.
	// Opt in to a larger integration budget there; ordinary runs stay bounded
	// to thirty seconds and all completion/replay assertions remain identical.
	if value := os.Getenv("ZENTRALE_RESTART_TEST_TIMEOUT"); value != "" {
		duration, err := time.ParseDuration(value)
		if err != nil || duration <= 0 {
			t.Fatalf("invalid ZENTRALE_RESTART_TEST_TIMEOUT %q", value)
		}
		return duration
	}
	return 30 * time.Second
}

// Real SSH preparation and CPU-emulated DuckDB can exceed the legacy fixture's
// five-second deadline. Keep a bounded integration deadline without changing
// any completion, replay, input-count or goal-intent assertions.
func waitForRestartAgent(t *testing.T, engine *Engine, agentID string) domain.Agent {
	t.Helper()
	timeout := time.NewTimer(restartTestTimeout(t))
	defer timeout.Stop()
	updates, unsubscribe := engine.Subscribe()
	defer unsubscribe()
	for {
		var record domain.Agent
		if err := engine.Store.Load("agent", agentID, &record); err != nil {
			t.Fatal(err)
		}
		if record.Status != "running" {
			return record
		}
		select {
		case <-updates:
		case <-timeout.C:
			t.Fatalf("agent did not finish: %+v", record)
		}
	}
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
