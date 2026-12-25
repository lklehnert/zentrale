package agent

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestShortChatDeliverFileUsesOnlyPinnedWorkspace(t *testing.T) {
	hostWorkspace := t.TempDir()
	if err := os.Chmod(hostWorkspace, 0700); err != nil {
		t.Fatal(err)
	}
	shell := shellPeerHandler("/bin/sh", os.Environ())
	var ownerRoot atomic.Value
	var reads, copies atomic.Int32
	engine, projectAgent, project := vmExecutionTestEngine(t, nil, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		root, _ := ownerRoot.Load().(string)
		switch {
		case root == "" || !strings.Contains(command, root):
			t.Error("access outside the pinned owner workspace")
			return 1
		case strings.Contains(command, "def open_workspace_file("):
			reads.Add(1)
		case strings.Contains(command, "--reflink=auto"):
			copies.Add(1)
		default:
			t.Error("unexpected operation on the pinned owner workspace")
			return 1
		}
		// Execute the actual host helper against the fixture workspace.
		return shell(strings.Replace(command, root, hostWorkspace, 1), input, stdout, stderr)
	})
	owner := addTestChatUser(t, engine, "delivery-owner")
	otherOwner := addTestChatUser(t, engine, "delivery-outsider")
	chat := createTestShortChat(t, engine, owner)
	sibling := createTestShortChat(t, engine, owner)
	scope, chatDirectory := engine.shortChatWorkspace(chat)
	_, siblingDirectory := engine.shortChatWorkspace(sibling)
	ownerRoot.Store("/tmp/zentrale-" + engine.installationID + "-workspace-" + scope)
	ctx := t.Context()

	if _, err := engine.deliverShortChatFile(ctx, chat, "files/result.txt"); err == nil {
		t.Fatal("delivery was allowed while short-chat execution was disabled")
	}
	machineID := project.MachineIDs[0]
	if _, err := engine.SaveShortChatSettings(ShortChatSettings{VMTarget: "machine:" + machineID}); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.deliverShortChatFile(ctx, chat, "files/result.txt"); !errors.Is(err, errShortChatFileNotFound) || reads.Load() != 0 {
		t.Fatalf("new chat did not fail without remote work: reads=%d err=%v", reads.Load(), err)
	}

	if _, err := engine.SaveShortChatSettings(ShortChatSettings{RetentionDays: 60, VMLifetimeDays: 14}); err != nil {
		t.Fatal(err)
	}
	placement := shortChatVMPlacement{TargetMachineID: machineID, MemberID: machineID, Stopped: true}
	if err := engine.Store.Save(shortChatVMKind, owner, "", placement); err != nil {
		t.Fatal(err)
	}
	forged := chat
	forged.ChatOwnerID = otherOwner
	for _, record := range []domain.Agent{projectAgent, forged} {
		if _, err := engine.deliverShortChatFile(ctx, record, "files/result.txt"); err == nil {
			t.Fatal("unrelated agent or forged owner was accepted")
		}
	}
	for _, name := range []string{"", "/etc/hosts", "../result.txt", "files/../result.txt", "files//result.txt", "files\\result.txt"} {
		if _, err := engine.deliverShortChatFile(ctx, chat, name); !errors.Is(err, errShortChatFileNotFound) {
			t.Fatalf("invalid path %q: %v", name, err)
		}
	}
	if reads.Load() != 0 {
		t.Fatalf("invalid scopes or paths reached the host: %d", reads.Load())
	}

	chatRoot := filepath.Join(hostWorkspace, chatDirectory)
	siblingRoot := filepath.Join(hostWorkspace, siblingDirectory)
	if err := os.MkdirAll(filepath.Join(chatRoot, "files"), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(chatRoot, siblingRoot); err != nil {
		t.Fatal(err)
	}
	const content = "generated in this chat"
	filename := "résultat.txt"
	resultPath := filepath.Join(chatRoot, "files", filename)
	if err := os.WriteFile(resultPath, []byte(content), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(resultPath, filepath.Join(chatRoot, "linked.txt")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Dir(resultPath), filepath.Join(chatRoot, "linked-dir")); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"linked.txt", "linked-dir/" + filename, "files", "missing.txt"} {
		if _, err := engine.deliverShortChatFile(ctx, chat, name); !errors.Is(err, errShortChatFileNotFound) {
			t.Fatalf("invalid file %q was not rejected by the bounded reader: %v", name, err)
		}
	}
	if _, err := engine.deliverShortChatFile(ctx, sibling, "files/"+filename); !errors.Is(err, errShortChatFileNotFound) {
		t.Fatalf("sibling reached a different chat through a directory symlink: %v", err)
	}

	largeFile := filepath.Join(chatRoot, "large.bin")
	if err := os.WriteFile(largeFile, nil, 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.Truncate(largeFile, MaxAttachmentBytes+1); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.deliverShortChatFile(ctx, chat, "large.bin"); !errors.Is(err, ErrWorkspaceFileTooLarge) {
		t.Fatalf("oversized file was not rejected: %v", err)
	}

	target, err := engine.ChatWorkspaceTarget(owner, chat.ID)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := engine.ChatWorkspaceTarget(otherOwner, chat.ID); err == nil {
		t.Fatal("foreign chat accessible")
	}
	read := func(name string, want error) {
		t.Helper()
		sent := false
		err := engine.ReadChatFile(ctx, target, name, WorkspaceFileLimit("text"), func(label string, size int64, source io.Reader) error {
			sent = true
			if want != nil || label != filename || size != int64(len(content)) {
				t.Fatal("unexpected file delivered", label, size)
			}
			data, err := io.ReadAll(source)
			if err != nil || string(data) != content {
				t.Fatal("incorrect file contents", err)
			}
			return nil
		})
		if !errors.Is(err, want) || sent != (want == nil) {
			t.Errorf("preview %q: sent=%t error=%v want %v", name, sent, err, want)
		}
	}
	read("files/"+filename, nil)
	read("large.bin", ErrWorkspaceFileTooLarge)
	read("linked-dir/"+filename, ErrWorkspaceFileNotFound)
	read("linked.txt", ErrWorkspaceFileNotFound)
	before := reads.Load()
	read(".zentrale-tmp/file", ErrWorkspaceFileNotFound)
	if err := engine.SetConversationVPN(owner, chat.ID, true); err != nil {
		t.Fatal(err)
	}
	read("files/"+filename, errConversationUnavailable)
	if before != reads.Load() {
		t.Fatal("stale policy or hidden path reached the remote host")
	}
	if err := engine.SetConversationVPN(owner, chat.ID, false); err != nil {
		t.Fatal(err)
	}

	result, err := engine.shortChatTool(ctx, chat, providers.Call{
		Name: domain.DeliverFileTool, Arguments: map[string]any{"path": "./files/" + filename},
	})
	if err != nil {
		t.Fatal(err)
	}
	file := result.(domain.FileDelivery)
	seedBranchMessages(t, engine, chat, []domain.Message{{
		ID: "delivery", Role: "tool", ToolName: domain.DeliverFileTool,
		Content: JSON(map[string]any{"result": file}), Attachments: []domain.Attachment{file.Attachment},
	}})
	if stored, ok, err := engine.loadShortChatPlacement(owner, machineID, ""); err != nil || !ok || stored != placement {
		t.Fatalf("delivery changed VM placement or stopped state: %+v, %t, %v", stored, ok, err)
	}

	seedBranchMessages(t, engine, chat, []domain.Message{{ID: "after-delivery", Role: "user", Content: "Thank you"}})
	branch, err := engine.BranchConversation(ctx, owner, chat.ID, "after-delivery", nil)
	if err != nil {
		t.Fatal(err)
	}
	_, branchDirectory := engine.shortChatWorkspace(branch)
	if data, err := os.ReadFile(filepath.Join(hostWorkspace, branchDirectory, "files", filename)); err != nil || string(data) != content || copies.Load() != 1 {
		t.Fatalf("fork did not copy the pinned remote workspace: %q, %v, copies=%d", data, err, copies.Load())
	}
	if err := engine.StopAndDeleteAgent(chat.ID); err != nil {
		t.Fatal(err)
	}
	assertDeliveredFile(t, engine, branch.ID, filename, content, readBranchMessages(t, engine, branch.ID)[0])
}

func assertDeliveredFile(t *testing.T, engine *Engine, chatID, filename, content string, message domain.Message) {
	t.Helper()
	var result struct {
		Result domain.FileDelivery `json:"result"`
	}
	if err := json.Unmarshal([]byte(message.Content), &result); err != nil {
		t.Fatal(err)
	}
	if len(message.Attachments) != 1 || result.Result != message.Attachments[0].Delivery() || message.Attachments[0].AgentID != chatID {
		t.Fatalf("delivery result and transcript attachment do not agree in the current chat: %+v", message)
	}
	meta, data, err := engine.DownloadAttachment(chatID, message.Attachments[0].ID)
	if err != nil || string(data) != content || meta.Name != filename || meta.Path != "" || meta.MachineID != "" {
		t.Fatalf("delivered file missing from scoped blob store: %+v, %q, %v", meta, data, err)
	}
}

func TestTruncatedShortChatDeliveryIsNeverStored(t *testing.T) {
	engine, _ := testEngine(t, nil)
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "truncated-delivery-owner"))
	id := domain.DeliveredAttachmentPrefix + NewID()
	if _, err := engine.uploadAttachment(context.Background(), chat.ID, id, "short.txt", 10, strings.NewReader("short")); !errors.Is(err, io.ErrUnexpectedEOF) {
		t.Fatalf("truncated attachment returned %v", err)
	}
	if _, _, err := engine.DownloadAttachment(chat.ID, id); err == nil {
		t.Fatal("partially transferred file was made downloadable")
	}
}
