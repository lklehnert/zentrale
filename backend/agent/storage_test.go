package agent

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/domain"
)

func TestProjectStoragePreservesOtherDataAndPinsSharedRoots(t *testing.T) {
	engine, _, project, machine := managedWorkspaceEngine(t)
	root := t.TempDir()
	unrelated := filepath.Join(root, "existing-user-data")
	if err := os.WriteFile(unrelated, []byte("preserve"), 0o600); err != nil {
		t.Fatal(err)
	}

	machine.Storage = []domain.StorageVolume{{ID: "large", Path: root, Shared: true}}
	machine.ID = "pool/one"
	connection, err := engine.Remote.Connector.Dial(context.Background(), "test-worker")
	if err != nil {
		t.Fatal(err)
	}
	defer connection.Close()

	first, err := engine.Remote.PrepareStorage(context.Background(), connection, machine, project)
	if err != nil ||
		len(first) != 1 ||
		first[0].HostPath != filepath.Join(root, "project-"+project.ID) ||
		first[0].GuestPath != "/mnt/zentrale-storage/large" {
		t.Fatal(first, err)
	}

	machine.ID = "pool/two"
	shared, err := engine.Remote.PrepareStorage(context.Background(), connection, machine, project)
	if err != nil || shared[0] != first[0] {
		t.Fatal("shared members diverged", shared, err)
	}

	machine.Storage[0].Path = t.TempDir()
	pinned, err := engine.Remote.PrepareStorage(context.Background(), connection, machine, project)
	if err != nil || pinned[0] != first[0] {
		t.Fatal("changing defaults moved existing storage", pinned, err)
	}

	if err := os.Remove(first[0].HostPath); err != nil {
		t.Fatal(err)
	}

	if _, err := engine.Remote.PrepareStorage(context.Background(), connection, machine, project); err == nil ||
		!strings.Contains(err.Error(), "missing on this machine") {
		t.Fatal("missing shared storage became an empty replacement", err)
	}

	if data, err := os.ReadFile(unrelated); err != nil || string(data) != "preserve" {
		t.Fatal("unrelated storage data changed", err)
	}
}

func TestReadOnlyInspectionCanFollowAJobWithoutSwitchingTheDefaultMachine(t *testing.T) {
	engine, record, project, machine := managedWorkspaceEngine(t)
	other := machine
	other.ID, other.WorkspaceRoot = "other-worker", t.TempDir()
	pool := domain.Pool{ID: "inspection-pool", MaxMachines: 2, KeyID: machine.KeyID, Sandbox: machine.Sandbox, WorkspaceRoot: machine.WorkspaceRoot, Machines: []domain.Machine{machine, other}}
	if err := engine.Store.Save("pool", pool.ID, "", pool); err != nil {
		t.Fatal(err)
	}
	project.MachineIDs, project.PoolIDs = nil, []string{pool.ID}
	if err := engine.Store.Save("project", project.ID, "", project); err != nil {
		t.Fatal(err)
	}
	machine.ID, other.ID = pool.ID+"/"+machine.ID, pool.ID+"/"+other.ID
	ctx := context.Background()
	initial, _, first, err := engine.connect(ctx, record)
	if err != nil {
		t.Fatal(err)
	}
	initial.Close()
	if err := os.WriteFile(filepath.Join(first.Directory, "script.py"), []byte("default-machine"), 0o600); err != nil {
		t.Fatal(err)
	}
	connection, _, second, release, err := engine.connectForJob(ctx, record, &executionRequest{
		MachineID: other.ID,
	})
	if err != nil {
		t.Fatal(err)
	}

	connection.Close()
	release()

	if err := os.WriteFile(filepath.Join(second.Directory, "script.py"), []byte("target-machine"), 0o600); err != nil {
		t.Fatal(err)
	}

	result, err := engine.Inspect(ctx, record, "read_file", map[string]any{
		"path":      "script.py",
		"machineId": other.ID,
	})
	if err != nil || result.(map[string]any)["content"] != "target-machine" {
		t.Fatal("approver inspected the wrong job filesystem", result, err)
	}

	var current domain.Agent
	if err := engine.Store.Load("agent", record.ID, &current); err != nil || current.MachineID != machine.ID {
		t.Fatal("inspection changed default machine", current, err)
	}
}
