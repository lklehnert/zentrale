package agent

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

func localBranchWorkspace(t *testing.T, engine *Engine, chat domain.Agent) string {
	t.Helper()
	root := t.TempDir()
	t.Setenv("ZENTRALE_SHORT_CHAT_VM_DIR", root)
	if _, err := engine.SaveShortChatSettings(ShortChatSettings{VMTarget: "local"}); err != nil {
		t.Fatal(err)
	}
	local := remote.LocalShortChatMachineID
	placement := shortChatVMPlacement{TargetMachineID: local, MemberID: local, Stopped: true}
	if err := engine.Store.Save(shortChatVMKind, chat.ChatOwnerID, "", placement); err != nil {
		t.Fatal(err)
	}
	scope, directory := engine.shortChatWorkspace(chat)
	return filepath.Join(root, engine.installationID, "workspaces", scope, directory)
}

func TestShortChatEditCopiesWorkspaceBeforeFirstToolCall(t *testing.T) {
	engine, _ := testEngine(t, nil)
	owner := addTestChatUser(t, engine, "edit-workspace")
	chat := createTestShortChat(t, engine, owner)
	root := localBranchWorkspace(t, engine, chat)
	const content = "generated in the original chat\x00\xff"
	const name = "Angebot Fürth.X84"
	if err := os.MkdirAll(filepath.Join(root, "files"), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "files", name), []byte(content), 0600); err != nil {
		t.Fatal(err)
	}
	seedBranchMessages(t, engine, chat, []domain.Message{{ID: "edit-this", Role: "user", Content: "Old request"}})
	useCodexTestProvider(t, engine, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		if strings.Contains(request.System, "user_authorization") {
			return providers.Result{Text: `{"risk_level":"low","user_authorization":"high","outcome":"allow","rationale":"The user requested the file."}`}, nil
		}
		if request.Messages[len(request.Messages)-1].Role == "tool" {
			return providers.Result{Text: "Done"}, nil
		}
		return responseCalls(providers.Call{ID: "get-file", Name: "mcp__workspace__deliver_file", Arguments: map[string]any{
			"path": "files/" + name,
		}}), nil
	}))
	text := "Attach files/" + name
	branch, err := engine.BranchConversation(t.Context(), owner, chat.ID, "edit-this", &text)
	if err != nil {
		t.Fatal(err)
	}
	if record := waitForAgent(t, engine, branch.ID); record.Status != "idle" {
		t.Fatal(record.Error)
	}
	history := readBranchMessages(t, engine, branch.ID)
	for _, message := range history {
		if message.ToolName == domain.DeliverFileTool {
			assertDeliveredFile(t, engine, branch.ID, name, content, message)
			return
		}
	}
	t.Fatalf("edited chat did not deliver the original working file: %+v", history)
}

func TestShortChatBranchesHaveIndependentWorkspaces(t *testing.T) {
	engine, _ := testEngine(t, nil)
	owner := addTestChatUser(t, engine, "branch-workspace")
	chat := createTestShortChat(t, engine, owner)
	root := localBranchWorkspace(t, engine, chat)
	seedBranchMessages(t, engine, chat, []domain.Message{{ID: "branch-point", Role: "user", Content: "Original"}})
	fork := func(parent domain.Agent) (domain.Agent, string) {
		t.Helper()
		point := readBranchMessages(t, engine, parent.ID)[0]
		branch, err := engine.BranchConversation(t.Context(), owner, parent.ID, point.ID, nil)
		if err != nil {
			t.Fatal(err)
		}
		_, directory := engine.shortChatWorkspace(branch)
		return branch, filepath.Join(filepath.Dir(root), directory)
	}
	// Other chats can have a VM placement before this one first runs code.
	if err := engine.SetConversationVPN(owner, chat.ID, true); err != nil {
		t.Fatal(err)
	}
	if err := engine.SetConversationRepository(owner, chat.ID, "git@example.org:team/app.git", false, false); err != nil {
		t.Fatal(err)
	}
	child, empty := fork(chat)
	if !child.RequireVPN || len(child.Repositories) != 1 || !child.Repositories[0].ReadOnly {
		t.Fatal("branch lost conversation permissions")
	}
	if err := engine.SetConversationVPN(owner, chat.ID, false); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(empty); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("fork allocated a workspace for an unused chat: %v", err)
	}
	for _, path := range []string{".zentrale-tmp", "empty folder"} {
		if err := os.MkdirAll(filepath.Join(root, path), 0700); err != nil {
			t.Fatal(err)
		}
	}
	write := func(path, contents string) {
		t.Helper()
		if err := os.WriteFile(path, []byte(contents), 0700); err != nil {
			t.Fatal(err)
		}
	}
	check := func(path, want string) {
		t.Helper()
		if data, err := os.ReadFile(path); err != nil || string(data) != want {
			t.Fatalf("%s: got %q, %v, want %q", path, data, err, want)
		}
	}
	write(filepath.Join(root, ".script"), "source")
	write(filepath.Join(root, ".zentrale-tmp", "work"), "temporary")
	if err := os.Symlink(".script", filepath.Join(root, "link")); err != nil {
		t.Fatal(err)
	}
	branch, copyRoot := fork(chat)
	check(filepath.Join(copyRoot, ".script"), "source")
	check(filepath.Join(copyRoot, ".zentrale-tmp", "work"), "temporary")
	if target, err := os.Readlink(filepath.Join(copyRoot, "link")); err != nil || target != ".script" {
		t.Fatalf("link was dereferenced: %q, %v", target, err)
	}
	if entry, err := os.Stat(filepath.Join(copyRoot, "empty folder")); err != nil || !entry.IsDir() {
		t.Fatalf("missing empty directory: %v", err)
	}
	if entry, err := os.Stat(filepath.Join(copyRoot, ".script")); err != nil || entry.Mode().Perm() != 0700 {
		t.Fatalf("executable mode lost: %v, %v", entry, err)
	}
	write(filepath.Join(copyRoot, "link"), "branch")
	check(filepath.Join(root, ".script"), "source")
	write(filepath.Join(root, ".script"), "changed")
	check(filepath.Join(copyRoot, ".script"), "branch")
	_, nested := fork(branch)
	write(filepath.Join(copyRoot, ".script"), "second edit")
	check(filepath.Join(nested, ".script"), "branch")
	if pending, err := engine.Store.PendingCleanup("short_chat_cleanup"); err != nil || len(pending) != 0 {
		t.Fatalf("published copies queued for removal: %v, %v", pending, err)
	}
	if err := engine.Store.RemoveAgents([]string{chat.ID}); err != nil {
		t.Fatal(err)
	}
	engine.cleanupShortChatDirectories(t.Context())
	if _, err := os.Stat(root); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("original workspace survived deletion: %v", err)
	}
	check(filepath.Join(copyRoot, ".script"), "second edit")
	check(filepath.Join(nested, ".script"), "branch")
}

func TestShortChatBranchCopyFailsClosedAndRetiresUnpublishedFiles(t *testing.T) {
	// Run cleanup explicitly so the background supervisor cannot win the race.
	engine, _ := retentionTestEngine(t)
	engine.ctx = t.Context()
	owner := addTestChatUser(t, engine, "branch-failure")
	chat := createTestShortChat(t, engine, owner)
	root := localBranchWorkspace(t, engine, chat)
	workspace := filepath.Dir(root)
	if err := os.MkdirAll(workspace, 0700); err != nil {
		t.Fatal(err)
	}
	seedBranchMessages(t, engine, chat, []domain.Message{
		{ID: "valid", Role: "user", Content: "Try again"},
		{ID: "missing-blob", Role: "user", Attachments: []domain.Attachment{{ID: "missing", AgentID: chat.ID}}},
	})
	// Never follow a replaced chat root, even if it points to another private directory.
	other := t.TempDir()
	if err := os.Symlink(other, root); err != nil {
		t.Fatal(err)
	}
	edit := "Edited"
	if _, err := engine.BranchConversation(t.Context(), owner, chat.ID, "valid", &edit); err == nil {
		t.Fatal("an unsafe source was accepted")
	}
	engine.cleanupShortChatDirectories(t.Context())
	if err := os.Remove(root); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(root, 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "file"), []byte("safe"), 0600); err != nil {
		t.Fatal(err)
	}
	// This branch fails in the transcript transaction after the files were copied.
	if _, err := engine.BranchConversation(t.Context(), owner, chat.ID, "missing-blob", &edit); err == nil {
		t.Fatal("branch with missing attachment unexpectedly committed")
	}
	if family, err := engine.ConversationBranches(t.Context(), owner, chat.ID); err != nil || len(family) != 1 {
		t.Fatalf("failed copy published a branch: %+v, %v", family, err)
	}
	if entries, err := os.ReadDir(workspace); err != nil || len(entries) != 2 {
		t.Fatalf("test did not reach the post-copy rollback: %v, %v", entries, err)
	}
	engine.cleanupShortChatDirectories(t.Context())
	if entries, err := os.ReadDir(workspace); err != nil || len(entries) != 1 || entries[0].Name() != filepath.Base(root) {
		t.Fatalf("unexpected directories after cleanup: %v, %v", entries, err)
	}
	if data, err := os.ReadFile(filepath.Join(root, "file")); err != nil || string(data) != "safe" {
		t.Fatalf("original workspace changed: %q, %v", data, err)
	}
}

func TestShortChatBranchSkipsExpiredWorkspaceBeforeCleanup(t *testing.T) {
	engine, backdate := retentionTestEngine(t)
	engine.ctx = t.Context()
	owner := addTestChatUser(t, engine, "branch-expired")
	chat := createTestShortChat(t, engine, owner)
	root := localBranchWorkspace(t, engine, chat)
	if err := os.MkdirAll(root, 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "expired"), []byte("old"), 0600); err != nil {
		t.Fatal(err)
	}
	seedBranchMessages(t, engine, chat, []domain.Message{{ID: "old", Role: "user", Content: "Earlier"}})
	backdate(shortChatVMKind, owner, time.Now().Add(-8*shortChatDay))
	branch, err := engine.BranchConversation(t.Context(), owner, chat.ID, "old", nil)
	if err != nil {
		t.Fatal(err)
	}
	_, directory := engine.shortChatWorkspace(branch)
	if _, err := os.Stat(filepath.Join(filepath.Dir(root), directory)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("branch recovered expired files: %v", err)
	}
}
