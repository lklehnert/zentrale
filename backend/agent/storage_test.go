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
