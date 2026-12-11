package agent

import (
	"context"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func TestLegacyDaemonJobReattachesWithoutReplay(t *testing.T) {
	engine, record, project := executionTestEngine(t, nil, shellPeerHandler("/bin/sh", os.Environ()))
	engine.Remote.Connector.NativeSessionsForTests = false
	ctx, cancel := context.WithTimeout(t.Context(), 15*time.Second)
	defer cancel()
	job := domain.Job{ID: NewID(), AgentID: record.ID, MachineID: project.MachineIDs[0], Status: "running", StartedAt: time.Now().UTC(), TimeoutMS: 30_000}
	if err := engine.Store.Save("job", job.ID, record.ID, job); err != nil {
		t.Fatal(err)
	}
	connection, err := engine.Remote.Connector.Dial(ctx, job.MachineID)
	if err != nil {
		t.Fatal(err)
	}
	defer connection.Close()
	gate := filepath.Join(t.TempDir(), "finish")
	marker := filepath.Join(t.TempDir(), "started")
	command := "printf x >> " + remote.Quote(marker) + "; while ! test -f " + remote.Quote(gate) + "; do sleep 0.02; done; printf complete"
	attached, detach := context.WithCancel(ctx)
	defer detach()
	finished := make(chan error, 1)
	go func() {
		_, err := remote.Run(remote.WithInvocation(attached, remote.Invocation{
			ID: job.ID, Timeout: 30 * time.Second, DetachOnCancel: func() bool { return true },
			Persist: func(generation string) error {
				receipt := daemonJobReceipt{Generation: generation}
				return engine.Store.SetCredential(daemonReceiptName(job.ID), []byte(JSON(receipt)))
			},
		}), connection, command)
		finished <- err
	}()
	for {
		if _, err := os.Stat(marker); err == nil {
			break
		}
		select {
		case err := <-finished:
			t.Fatalf("legacy job exited before detaching: %v", err)
		case <-ctx.Done():
			t.Fatal(ctx.Err())
		case <-time.After(20 * time.Millisecond):
		}
	}
	detach()
	<-finished
	engine.Close()
	restarted, err := New(engine.Store, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer restarted.Close()
	if err := os.WriteFile(gate, nil, 0600); err != nil {
		t.Fatal(err)
	}
	for {
		if err := engine.Store.Load("job", job.ID, &job); err != nil {
			t.Fatal(err)
		}
		if job.Status != "running" {
			break
		}
		select {
		case <-ctx.Done():
			t.Fatal(ctx.Err())
		case <-time.After(20 * time.Millisecond):
		}
	}
	if starts, err := os.ReadFile(marker); job.Status != "completed" || job.Output != "complete" || err != nil || string(starts) != "x" {
		t.Fatalf("legacy job was lost or replayed: %+v, starts = %q, err = %v", job, starts, err)
	}
}
