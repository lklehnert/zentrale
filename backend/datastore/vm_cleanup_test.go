package datastore

import (
	"database/sql"
	"errors"
	"os"
	"path/filepath"
	"testing"
)

func TestAgentDeletionResumesCleanupAfterReopen(t *testing.T) {
	path := filepath.Join(t.TempDir(), "agent-deletion.sqlite")
	store, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { store.Close() }()
	for _, row := range []struct {
		kind, id, parent string
		data             map[string]any
	}{
		{"agent", "child", "project", map[string]any{"role": "subagent", "projectId": "project"}},
		{"job", "job", "child", map[string]any{"agentId": "child", "machineId": "original", "status": "running"}},
		{"job", "historical", "child", map[string]any{"agentId": "child", "machineId": "original", "status": "running"}},
		{"message", "message", "child", map[string]any{"agentId": "child"}},
	} {
		if err := store.Save(row.kind, row.id, row.parent, row.data); err != nil {
			t.Fatal(err)
		}
	}
	directory := store.CodexChatDirectory("child")
	if err := os.MkdirAll(directory, 0700); err != nil {
		t.Fatal(err)
	}
	if err := store.BeginAgentDeletion([]string{"child"}, []ResourceWrite{
		{Kind: "job_stop", ID: "job", Value: make(chan int)},
	}); err == nil {
		t.Fatal("an invalid stop receipt committed the deletion")
	}
	if err := store.Load("agent", "child", &map[string]any{}); err != nil {
		t.Fatalf("the agent was removed without a durable stop receipt: %v", err)
	}
	if err := store.BeginAgentDeletion([]string{"child"}, []ResourceWrite{
		{Kind: "job_stop", ID: "job", Value: map[string]string{"id": "job", "machineId": "original", "targetAgentId": "child"}},
	}); err != nil {
		t.Fatal(err)
	}
	if err := store.Close(); err != nil {
		t.Fatal(err)
	}
	store, err = Open(path)
	if err != nil {
		t.Fatal(err)
	}
	var data map[string]any
	if err := store.Load("agent", "child", &data); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("the deleted agent was visible after restart: %v", err)
	}
	ids, err := store.PendingAgentDeletions(t.Context())
	if err != nil || len(ids) != 1 || ids[0] != "child" {
		t.Fatalf("the deletion was not retained: %v, %v", ids, err)
	}
	if err := store.Load("job_stop", "job", &data); err != nil ||
		data["machineId"] != "original" || data["targetAgentId"] != "child" {
		t.Fatalf("the live job stop was not durable: %v, %v", data, err)
	}
	if err := store.Load("job_stop", "historical", &data); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("the historical job acquired an unintended stop receipt: %v", err)
	}
	if err := store.PurgeDeletedAgent(t.Context(), ids[0]); err != nil {
		t.Fatal(err)
	}
	if err := store.Load("message", "message", &data); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("the transcript was not purged: %v", err)
	}
	if _, err := os.Stat(directory); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("the Codex directory was not removed: %v", err)
	}
}

func TestDeletionOutboxIsAtomicAndSurvivesDatabaseReopen(t *testing.T) {
	path := filepath.Join(t.TempDir(), "outbox.sqlite")
	store, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	for _, item := range []struct {
		kind, id, parent string
		value            any
	}{
		{"machine", "host", "", map[string]any{"id": "host", "host": "example.invalid"}},
		{"agent", "main", "project", map[string]any{"id": "main", "projectId": "project"}},
		{"microvm", "main:host", "main", map[string]any{"agentId": "main", "projectId": "project", "machineId": "host", "workspace": "/original"}},
	} {
		if err := store.Save(item.kind, item.id, item.parent, item.value); err != nil {
			t.Fatal(err)
		}
	}
	// Failure after queueing and resource removal must roll both back.
	if _, err := store.db.Exec("ALTER TABLE events RENAME TO unavailable_events"); err != nil {
		t.Fatal(err)
	}
	if err := store.RemoveAgents([]string{"main"}); err == nil {
		t.Fatal("expected failed transaction")
	}
	pending, err := store.PendingCleanup("vm_cleanup")
	if err != nil || len(pending) != 0 {
		t.Fatal("outbox escaped rollback", pending, err)
	}
	if err := store.Load("agent", "main", &map[string]any{}); err != nil {
		t.Fatal("agent escaped rollback", err)
	}
	if _, err := store.db.Exec("ALTER TABLE unavailable_events RENAME TO events"); err != nil {
		t.Fatal(err)
	}
	if err := store.RemoveAgents([]string{"main"}); err != nil {
		t.Fatal(err)
	}
	if err := store.Close(); err != nil {
		t.Fatal(err)
	}
	store, err = Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	pending, err = store.PendingCleanup("vm_cleanup")
	if err != nil || len(pending) != 1 || pending[0]["ownerId"] != "main" || pending[0]["targetProjectId"] != "project" || pending[0]["targetConfiguration"] == nil {
		t.Fatal("durable cleanup lost", pending, err)
	}
	if pending[0]["agentId"] != nil || pending[0]["projectId"] != nil {
		t.Fatal("cleanup still belongs to deleted records", pending)
	}
}
