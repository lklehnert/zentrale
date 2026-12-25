package agent

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func retentionTestEngine(t *testing.T) (*Engine, func(string, string, time.Time)) {
	t.Helper()
	filename := filepath.Join(t.TempDir(), "retention.sqlite")
	store, err := datastore.Open(filename)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = store.Close() })
	db, err := sql.Open("sqlite3", filename)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = db.Close() })

	engine := &Engine{
		Store: store, Remote: remote.NewManager(nil), installationID: strings.Repeat("b", 32), preparing: make(map[string]int),
	}
	t.Cleanup(engine.workers.Wait)
	return engine, func(kind, id string, when time.Time) {
		t.Helper()
		table := map[string]string{"agent": "conversations", "message": "transcript", shortChatVMKind: "placements"}[kind]
		if _, err := db.Exec(`UPDATE `+table+` SET created_at=? WHERE kind=? AND id=?`,
			when.UTC().Format("2006-01-02 15:04:05.000+00:00"), kind, id); err != nil {
			t.Fatal(err)
		}
	}
}

func TestShortChatRetentionRestartsOnMessageAndKeepsAtLeastHalfAfterUnpin(t *testing.T) {
	engine, backdate := retentionTestEngine(t)
	now := time.Now().UTC()
	settings, err := engine.ShortChatSettings()
	if err != nil || settings.RetentionDays != 45 || settings.VMLifetimeDays != 7 {
		t.Fatalf("unexpected defaults: %+v, %v", settings, err)
	}

	const owner, project = "chat-owner", "untouched-project"
	for _, chat := range []domain.Agent{
		{ID: "expired", ChatOwnerID: owner, Role: "main"},
		{ID: "pinned", ChatOwnerID: owner, Role: "main", ChatPinned: true},
		{ID: "older-unpinned", ChatOwnerID: owner, Role: "main", ChatPinned: true},
		{ID: "younger-unpinned", ChatOwnerID: owner, Role: "main", ChatPinned: true},
		{ID: "reused", ChatOwnerID: owner, Role: "main"},
		{ID: "queued", ChatOwnerID: owner, Role: "main"},
		{ID: "busy", ChatOwnerID: owner, Role: "main"},
		{ID: project, ProjectID: project, Role: "main"},
	} {
		if err := engine.Store.Save("agent", chat.ID, chat.ProjectID, chat); err != nil {
			t.Fatal(err)
		}
		age := 60 * shortChatDay
		if chat.ID == "younger-unpinned" {
			age = 10 * shortChatDay
		}
		backdate("agent", chat.ID, now.Add(-age))
	}

	for _, id := range []string{"older-unpinned", "younger-unpinned"} {
		if err := engine.SetConversationPinned(owner, id, false); err != nil {
			t.Fatal(err)
		}
	}
	if err := engine.Store.Save("message", "new-message", "reused", domain.Message{Role: "user", Content: "back again"}); err != nil {
		t.Fatal(err)
	}
	if err := engine.Store.Save("agent_input", "new-input", "queued", domain.AgentInput{AgentID: "queued", Status: "queued"}); err != nil {
		t.Fatal(err)
	}
	if err := engine.Store.Save("message", "expired-message", "expired", domain.Message{Role: "user"}); err != nil {
		t.Fatal(err)
	}
	backdate("message", "expired-message", now.Add(-59*shortChatDay))
	if err := engine.Store.SaveAttachment(domain.Attachment{AgentID: "expired", ID: "file"}, []byte("data")); err != nil {
		t.Fatal(err)
	}
	if err := engine.Store.Save(shortChatVMKind, owner, "", shortChatVMPlacement{MemberID: "old-host"}); err != nil {
		t.Fatal(err)
	}
	engine.preparing["busy"] = 1

	exists := func(kind, id string, want bool) {
		t.Helper()
		var row map[string]any
		err := engine.Store.Load(kind, id, &row)
		if (want && err != nil) || (!want && !errors.Is(err, sql.ErrNoRows)) {
			t.Fatalf("%s %s exists=%t: %v", kind, id, want, err)
		}
	}

	engine.pruneShortChats(context.Background(), now.Add(22*shortChatDay))
	exists("agent", "expired", false)
	exists("message", "expired-message", false)
	if _, _, err := engine.Store.Attachment("expired", "file"); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("expired attachment was not removed: %v", err)
	}
	rows, err := engine.Store.PendingCleanup("short_chat_cleanup")
	if err != nil || len(rows) != 1 || stringArg(rows[0], "memberId") != "old-host" {
		t.Fatalf("deletion did not retain its cleanup target: %v, %v", rows, err)
	}
	for _, id := range []string{"older-unpinned", "younger-unpinned", "reused", "queued", "busy", "pinned", project} {
		exists("agent", id, true)
	}

	engine.pruneShortChats(context.Background(), now.Add(22*shortChatDay+13*time.Hour))
	exists("agent", "older-unpinned", false)
	exists("agent", "younger-unpinned", true)

	engine.pruneShortChats(context.Background(), now.Add(36*shortChatDay))
	exists("agent", "younger-unpinned", false)
	exists("agent", "reused", true)
	exists("agent", "queued", true)

	engine.pruneShortChats(context.Background(), now.Add(46*shortChatDay))
	exists("agent", "reused", false)
	exists("agent", "queued", false)
	for _, id := range []string{"busy", "pinned", project} {
		exists("agent", id, true)
	}
}

func TestShortChatLocalVMExpiryRemovesDiskAndWorkspaceWithoutBoot(t *testing.T) {
	if _, err := exec.LookPath("python3"); err != nil {
		t.Skip("local VM lifecycle requires Python")
	}
	root := t.TempDir()
	t.Setenv("ZENTRALE_SHORT_CHAT_VM_DIR", root)
	engine, backdate := retentionTestEngine(t)
	chat := domain.Agent{ID: "chat", ChatOwnerID: "owner"}
	scope, directory := engine.shortChatWorkspace(chat)
	local := remote.LocalShortChatMachineID
	placement := shortChatVMPlacement{TargetMachineID: local, MemberID: local, Stopped: true, UsedAt: time.Now()}
	if err := engine.Store.Save(shortChatVMKind, chat.ChatOwnerID, "", placement); err != nil {
		t.Fatal(err)
	}

	installation := filepath.Join(root, engine.installationID)
	key := sha256.Sum256([]byte(engine.installationID + "\x00" + scope))
	workspace := filepath.Join(installation, "workspaces", scope)
	answer := filepath.Join(workspace, directory, "answer.txt")
	disk := filepath.Join(installation, "runtime", "projects", fmt.Sprintf("%x", key), "root.qcow2")
	for _, filename := range []string{answer, disk} {
		if err := os.MkdirAll(filepath.Dir(filename), 0700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filename, []byte("demo"), 0600); err != nil {
			t.Fatal(err)
		}
	}

	if err := streamLocalChatFile(workspace, directory+"/answer.txt", MaxAttachmentBytes, func(size int64, reader io.Reader) error {
		data, err := io.ReadAll(reader)
		if err != nil || size != 4 || string(data) != "demo" {
			t.Fatalf("unexpected local file: %d, %q, %v", size, data, err)
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(installation, filepath.Join(workspace, directory, "alias")); err != nil {
		t.Fatal(err)
	}
	if err := streamLocalChatFile(workspace, directory+"/alias/irrelevant.txt", MaxAttachmentBytes, func(int64, io.Reader) error {
		t.Fatal("local reader followed a symlink")
		return nil
	}); !errors.Is(err, ErrWorkspaceFileNotFound) {
		t.Fatalf("unexpected symlink response: %v", err)
	}

	removedChat := domain.Agent{ID: "removed-chat", ChatOwnerID: chat.ChatOwnerID, Role: "main"}
	_, removedDirectory := engine.shortChatWorkspace(removedChat)
	removedWorkspace := filepath.Join(workspace, removedDirectory)
	if err := os.Mkdir(removedWorkspace, 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(answer, filepath.Join(removedWorkspace, "other-chat-file")); err != nil {
		t.Fatal(err)
	}
	if err := engine.Store.Save("agent", removedChat.ID, "", removedChat); err != nil {
		t.Fatal(err)
	}
	if err := engine.Store.RemoveAgents([]string{removedChat.ID}); err != nil {
		t.Fatal(err)
	}
	engine.cleanupShortChatDirectories(context.Background())
	if _, err := os.Stat(removedWorkspace); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("removed chat still has a workspace: %v", err)
	}
	if _, err := os.Stat(answer); err != nil {
		t.Fatalf("other chat's files were touched: %v", err)
	}

	backdate(shortChatVMKind, chat.ChatOwnerID, time.Now().Add(-8*shortChatDay))
	engine.reconcileShortChatVMs(context.Background())
	if err := engine.Store.Load(shortChatVMKind, chat.ChatOwnerID, &placement); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("expired VM receipt was retained: %v", err)
	}
	for _, path := range []string{workspace, disk} {
		if _, err := os.Stat(path); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("expired VM file %q survived: %v", path, err)
		}
	}
}

func TestConversationWorkspacesFollowRetentionAcrossTargets(t *testing.T) {
	root := t.TempDir()
	t.Setenv("ZENTRALE_SHORT_CHAT_VM_DIR", root)
	engine, backdate := retentionTestEngine(t)
	chat := domain.Agent{ID: "moving", ChatOwnerID: "owner", Role: "main", ChatPinned: true}
	var paths []string
	for _, target := range []string{"machine:one", "pool:two"} {
		chat.ExecutionTarget = target
		if err := engine.Store.Save("agent", chat.ID, "", chat); err != nil {
			t.Fatal(err)
		}
		key := vmAccount(chat)
		placement := shortChatVMPlacement{TargetMachineID: remote.LocalShortChatMachineID, MemberID: remote.LocalShortChatMachineID, Stopped: true}
		if err := engine.Store.Save(shortChatVMKind, key, "", placement); err != nil {
			t.Fatal(err)
		}
		backdate(shortChatVMKind, key, time.Now().Add(-20*shortChatDay))
		if err := engine.recordChatWorkspace(chat, placement); err != nil {
			t.Fatal(err)
		}
		scope, dir := engine.shortChatWorkspace(chat)
		path := filepath.Join(root, engine.installationID, "workspaces", scope, dir)
		paths = append(paths, path)
		if err := os.MkdirAll(path, 0700); err != nil {
			t.Fatal(err)
		}
	}
	if paths[0] == paths[1] {
		t.Fatal("targets share a directory")
	}
	engine.reconcileShortChatVMs(t.Context())
	for _, path := range paths {
		if _, err := os.Stat(path); err != nil {
			t.Fatal("removed a pinned workspace", err)
		}
	}
	if err := engine.Store.RemoveAgents([]string{chat.ID}); err != nil {
		t.Fatal(err)
	}
	if rows, err := engine.Store.PendingCleanup("short_chat_cleanup"); err != nil || len(rows) != 2 {
		t.Fatal("lost placement on removal", rows, err)
	}
	engine.cleanupShortChatDirectories(t.Context())
	for _, path := range paths {
		if _, err := os.Stat(path); !os.IsNotExist(err) {
			t.Fatal("retained a deleted workspace", err)
		}
	}
	if rows, err := engine.Store.PendingCleanup("short_chat_cleanup"); err != nil || len(rows) != 0 {
		t.Fatal("cleanup receipts left", rows, err)
	}
}

func TestLastChatRetiresPlacementAndClearsOnlyItsReceipts(t *testing.T) {
	root := t.TempDir()
	t.Setenv("ZENTRALE_SHORT_CHAT_VM_DIR", root)
	engine, _ := retentionTestEngine(t)
	chat := domain.Agent{ID: "first", ChatOwnerID: "owner", ExecutionTarget: "pool:team", Role: "main"}
	local := remote.LocalShortChatMachineID
	placement := shortChatVMPlacement{TargetMachineID: local, MemberID: local, Stopped: true}
	scope, _ := engine.shortChatWorkspace(chat)
	folder := filepath.Join(root, engine.installationID, "workspaces", scope)
	for _, id := range []string{"first", "second"} {
		chat.ID = id
		if err := engine.Store.Save("agent", id, "", chat); err != nil {
			t.Fatal(err)
		}
		if err := engine.recordChatWorkspace(chat, placement); err != nil {
			t.Fatal(err)
		}
		_, dir := engine.shortChatWorkspace(chat)
		if err := os.MkdirAll(filepath.Join(folder, dir), 0700); err != nil {
			t.Fatal(err)
		}
	}
	if err := engine.Store.RemoveAgents([]string{"first"}); err != nil {
		t.Fatal(err)
	}
	engine.reconcileShortChatVMs(t.Context())
	engine.cleanupShortChatDirectories(t.Context())
	if contents, err := os.ReadDir(folder); err != nil || len(contents) != 1 {
		t.Fatal("shared VM removed too early", err)
	}
	if err := engine.Store.RemoveAgents([]string{"second"}); err != nil {
		t.Fatal(err)
	}
	if err := engine.Store.Save("short_chat_cleanup", "foreign", "", map[string]string{"id": "foreign", "ownerId": "other", "memberId": local}); err != nil {
		t.Fatal(err)
	}
	engine.reconcileShortChatVMs(t.Context())
	if _, err := os.Stat(folder); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("workspace remains after last chat: %v", err)
	}
	if owners, err := engine.Store.ShortChatVMOwners(); err != nil || len(owners) > 0 {
		t.Fatal("empty placement survived", owners, err)
	}
	if pending, err := engine.Store.PendingCleanup("short_chat_cleanup"); err != nil || len(pending) != 1 || pending[0]["id"] != "foreign" {
		t.Fatal("cleanup not scoped to the retired VM", pending, err)
	}
}

func TestRemovalPreservesWorkspaceRouteUntilClean(t *testing.T) {
	engine, _ := testEngine(t, nil)
	for _, m := range []domain.Machine{{ID: "jump"}, {ID: "worker", Jumps: []string{"jump"}}} {
		if err := engine.Store.Save("machine", m.ID, "", m); err != nil {
			t.Fatal(err)
		}
	}
	if err := engine.Store.Save("short_chat_cleanup", "pending", "", map[string]string{"id": "pending", "memberId": "worker", "ownerId": "owner", "retryAt": "2099-01-01T00:00:00Z"}); err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"worker", "jump"} {
		if err := engine.Delete("machine", id); err == nil || !strings.Contains(err.Error(), "chat workspaces") {
			t.Fatalf("lost cleanup route %s: %v", id, err)
		}
	}
	if err := engine.Store.RetireChatPlacement("owner", "worker"); err != nil {
		t.Fatal(err)
	}
	if err := engine.Delete("machine", "jump"); err != nil {
		t.Fatal(err)
	}
}
