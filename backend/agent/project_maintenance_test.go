package agent

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func TestProjectMaintenanceStopsOnlyItsOwnWork(t *testing.T) {
	engine, main := testEngine(t, nil)
	worker, cancel := context.WithCancel(t.Context())
	defer cancel()
	engine.mu.Lock()
	engine.running[main.ID] = cancel
	engine.mu.Unlock()
	defer func() {
		engine.mu.Lock()
		delete(engine.running, main.ID)
		engine.mu.Unlock()
	}()
	if err := engine.Store.Save("project", "another-project", "", domain.Project{ID: "another-project"}); err != nil {
		t.Fatal(err)
	}
	if err := engine.StartProjectMaintenance(main.ProjectID, "non-owner", "delete", "", ""); err == nil {
		t.Fatal("non-owner started deletion")
	}
	if worker.Err() != nil {
		t.Fatal("the admission check stopped a worker")
	}
	if err := engine.StartProjectMaintenance(main.ProjectID, domain.InitialUserID, "delete", "", ""); err != nil {
		t.Fatal(err)
	}
	select {
	case <-worker.Done():
	case <-time.After(3 * time.Second):
		t.Fatal("the operation did not stop the running agent")
	}
	if operation := engine.ProjectOperation(main.ProjectID); !operation.Active || operation.Phase != "stopping" {
		t.Fatal("the project must stay locked until the worker exits", operation)
	}
	if _, err := createTestAgent(engine, main.ProjectID, "Blocked", main.ProviderID); !errors.Is(err, errProjectOperationActive) {
		t.Fatal("new conversations must wait for the operation", err)
	}
	if _, err := createTestAgent(engine, "another-project", "Available", main.ProviderID); err != nil {
		t.Fatal("unrelated conversation blocked", err)
	}
	engine.mu.Lock()
	delete(engine.running, main.ID)
	engine.mu.Unlock()
	deadline := time.Now().Add(5 * time.Second)
	for engine.ProjectOperation(main.ProjectID).Active && time.Now().Before(deadline) {
		time.Sleep(10 * time.Millisecond)
	}
	var project domain.Project
	if engine.ProjectOperation(main.ProjectID).Active || engine.Store.Load("project", main.ProjectID, &project) == nil {
		t.Fatal("project deletion did not finish")
	}
}
