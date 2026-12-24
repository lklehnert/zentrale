package agent

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

func TestAttachmentQueueReceiptsAndHistoryMetadata(t *testing.T) {
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) {
		t.Error("queued input leaked into a model turn")
		return providers.Result{}, nil
	}))
	// Keep the queue inactive without starting a worker; exercise delivery directly.
	engine.mu.Lock()
	engine.running[record.ID] = func() {}
	engine.mu.Unlock()
	defer func() { engine.mu.Lock(); delete(engine.running, record.ID); engine.mu.Unlock() }()
	data := []byte("\x89PNG\r\n\x1a\nimage")
	a, err := engine.UploadAttachment(context.Background(), record.ID, "picture", "picture.png", "image/png", bytes.NewReader(data))
	if err != nil {
		t.Fatal(err)
	}
	input, err := engine.SubmitInputWithAttachments(record.ID, "receipt", "", "queue", []string{a.ID})
	if err != nil || input.Status != "queued" || len(input.Attachments) != 1 {
		t.Fatal(input, err)
	}
	if _, err := engine.SubmitInputWithAttachments(record.ID, "receipt", "", "queue", []string{a.ID}); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.SubmitInput(record.ID, "receipt", "", "queue"); err == nil {
		t.Fatal("receipt attachment mismatch accepted")
	}
	if history, err := engine.Store.MessageHistory(t.Context(), record.ID); err != nil || len(history) != 0 {
		t.Fatal("queued input leaked into history", history, err)
	}
	engine.configMu.Lock()
	delivered, err := engine.deliverInputs(record.ID)
	engine.configMu.Unlock()
	if err != nil || !delivered {
		t.Fatal(delivered, err)
	}
	history, err := engine.Store.MessageHistory(t.Context(), record.ID)
	if err != nil || len(history) != 1 || history[0].Content != "" || len(history[0].Attachments) != 1 {
		t.Fatal(history, err)
	}
	if _, err := engine.SubmitInputWithAttachments(record.ID, "receipt", "", "queue", []string{a.ID}); err != nil {
		t.Fatal("delivered receipt retry failed", err)
	}
}

func TestAttachmentSandboxNeverRecoversOrResetsVM(t *testing.T) {
	var stages, stops atomic.Int32
	engine, record, project := executionTestEngine(t, nil, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		command = strings.ReplaceAll(command, `'"'"'`, `'`)
		if strings.Contains(command, " 'ensure'") {
			fmt.Fprintln(stdout, "microvm")
			return 0
		}
		_, _ = io.Copy(io.Discard, input)
		if strings.Contains(command, " 'stage'") {
			stages.Add(1)
			fmt.Fprintln(stdout, `ZENTRALE_VM_RECOVERY_REQUIRED {"reason":"unresponsive"}`)
			return 75
		}
		if strings.Contains(command, " 'stop'") || strings.Contains(command, " 'reset'") {
			stops.Add(1)
		}
		fmt.Fprint(stdout, `{}`)
		return 0
	})
	machine, err := engine.Remote.Connector.Machine(project.MachineIDs[0])
	if err != nil {
		t.Fatal(err)
	}
	machine.Sandbox = remote.SandboxMicroVM
	connection, err := engine.Remote.Connector.Dial(context.Background(), machine.ID)
	if err != nil {
		t.Fatal(err)
	}
	defer connection.Close()
	_, _, err = engine.sandboxWithRecovery(context.Background(), connection, machine, remote.Execution{AgentID: record.ID, ProjectID: project.ID, Workspace: project.Directory, Command: "true", Tooling: true}, false)
	var recovery *remote.VMRecoveryRequired
	if !errors.As(err, &recovery) || stages.Load() != 1 || stops.Load() != 0 {
		t.Fatalf("attachment triggered recovery: stages=%d stops=%d error=%v", stages.Load(), stops.Load(), err)
	}
}

func TestAttachmentRestagesAfterConfirmedVMInterruption(t *testing.T) {
	for _, tc := range []struct {
		name       string
		interrupt  int32
		exitStatus int
		runs       int32
	}{
		{"check", 1, 77, 2},
		{"upload acknowledgement", 2, 77, 3},
		{"ordinary failure with a marker", 1, 1, 1},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var stages, runs, stops atomic.Int32
			shell := shellPeerHandler("/bin/sh", os.Environ())
			engine, record, _ := vmExecutionTestEngine(t, nil, func(command string, input io.Reader, stdout, stderr io.Writer) int {
				if !strings.Contains(command, "<zentrale-microvm>") {
					return shell(command, input, stdout, stderr)
				}
				command = strings.ReplaceAll(command, `'"'"'`, `'`)
				switch {
				case strings.Contains(command, " 'ensure'"), strings.Contains(command, " 'select'"):
					fmt.Fprintln(stdout, "microvm")
				case strings.Contains(command, " 'stage'"):
					io.Copy(io.Discard, input)
					fmt.Fprintf(stdout, "/tmp/test-vm/session/requests/%032x\n", stages.Add(1))
				case strings.Contains(command, " 'stop'"), strings.Contains(command, " 'reset'"):
					stops.Add(1)
					fmt.Fprintln(stdout, `{}`)
				case strings.Contains(command, " 'run'"):
					run := runs.Add(1)
					if !strings.Contains(command, fmt.Sprintf("/%032x", run)) {
						t.Error("replayed a VM invocation instead of staging a fresh one")
					}
					if tc.interrupt == 2 && run == 2 {
						data, err := io.ReadAll(input)
						if err != nil || string(data) != "attachment" {
							t.Error("upload did not receive the original bytes", err)
						}
					}
					if run == tc.interrupt {
						fmt.Fprintln(stderr, `ZENTRALE_VM_INVOCATION_INTERRUPTED {"reason":"supervisor_stopped"}`)
						return tc.exitStatus
					}
					if tc.interrupt == 2 && run == 1 {
						fmt.Fprintln(stdout, "missing")
					} else {
						fmt.Fprintln(stdout, "present")
					}
				}
				return 0
			})
			release := engine.useEnvironment(record.ID)
			defer release()
			attachment := domain.Attachment{ID: "document", AgentID: record.ID, ProjectID: record.ProjectID, Name: "document.txt"}
			result, err := engine.stageAttachment(context.Background(), record, attachment, attachment.Name, []byte("attachment"))
			if (err == nil) != (tc.exitStatus == 77) || runs.Load() != tc.runs || stages.Load() != tc.runs || stops.Load() != 0 {
				t.Fatalf("attachment=%+v error=%v stages=%d runs=%d stops=%d", result, err, stages.Load(), runs.Load(), stops.Load())
			}
		})
	}
}

func TestAttachmentRestoresOnCurrentMachineAfterProjectMove(t *testing.T) {
	data := []byte("\x89PNG\r\n\x1a\nimage")
	shell := shellPeerHandler("/bin/sh", os.Environ())
	var stages, runs atomic.Int32
	engine, record, project := vmExecutionTestEngine(t, nil, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		if !strings.Contains(command, "<zentrale-microvm>") {
			return shell(command, input, stdout, stderr)
		}
		command = strings.ReplaceAll(command, `'"'"'`, `'`)
		switch {
		case strings.Contains(command, " 'ensure'"), strings.Contains(command, " 'select'"):
			fmt.Fprintln(stdout, "microvm")
		case strings.Contains(command, " 'stage'"):
			var request struct {
				Execution struct {
					Command string
				}
			}
			if err := json.NewDecoder(input).Decode(&request); err != nil {
				t.Errorf("decode staged attachment operation: %v", err)
				return 1
			}
			if !strings.HasPrefix(request.Execution.Command, "{ exec python3 -I -u - ") {
				t.Error("attachment helper must replace the guest shell without forking")
			}
			fmt.Fprintf(stdout, "/tmp/test-vm/session/requests/%032x\n", stages.Add(1))
		case strings.Contains(command, " 'run'"):
			if runs.Add(1) == 1 {
				fmt.Fprintln(stdout, "missing")
			} else if actual, err := io.ReadAll(input); err != nil || !bytes.Equal(actual, data) {
				t.Errorf("staged wrong attachment: %v", err)
			}
		}
		return 0
	})
	attachment := domain.Attachment{
		ID: "picture", AgentID: record.ID, ProjectID: project.ID,
		Name: "picture.png", MimeType: "image/png", Size: int64(len(data)),
		Path: "/old/scratch/attachments/picture/picture.png", MachineID: "previous-machine",
	}
	if err := engine.Store.SaveAttachment(attachment, data); err != nil {
		t.Fatal(err)
	}
	restored, image, err := engine.restoreMessageAttachment(t.Context(), record, attachment)
	if err != nil {
		t.Fatal(err)
	}
	if runs.Load() != 2 || stages.Load() != 2 {
		t.Fatalf("expected one check and one upload, got %d calls", runs.Load())
	}
	if restored.MachineID != project.MachineIDs[0] || restored.Path != "/tmp/zentrale/attachments/picture/picture.png" || !bytes.Equal(image, data) {
		t.Fatalf("restored attachment uses the wrong machine, path or content: %+v", restored)
	}
	if stored, _, err := engine.Store.Attachment(record.ID, attachment.ID); err != nil || stored != attachment {
		t.Fatal("restoration modified persisted attachment metadata", err)
	}
}

func TestAttachmentCountPerMessage(t *testing.T) {
	engine, record := testEngine(t, nil)
	data := []byte("file")
	ids := make([]string, 31)
	for index := range ids {
		ids[index] = fmt.Sprintf("file-%d", index+1)
		attachment := domain.Attachment{
			ID:        ids[index],
			AgentID:   record.ID,
			ProjectID: record.ProjectID,
			Name:      ids[index] + ".txt",
			Size:      int64(len(data)),
		}
		if err := engine.Store.SaveAttachment(attachment, data); err != nil {
			t.Fatal(err)
		}
	}

	attachments, err := engine.inputAttachments(record, ids[:30])
	if err != nil || len(attachments) != 30 {
		t.Fatalf("expected 30 accepted attachments, got %d: %v", len(attachments), err)
	}

	if _, err := engine.inputAttachments(record, ids); !errors.Is(err, errTooManyAttachments) {
		t.Fatalf("expected an attachment count error for 31 files, got %v", err)
	}
}

func TestAttachmentValidationLimitsAndScope(t *testing.T) {
	engine, record := testEngine(t, providerFunction(func(context.Context, providers.Request) (providers.Result, error) { return providers.Result{}, nil }))
	untitled := record
	untitled.Name = "Neue Unterhaltung"
	if err := engine.nameFirstConversation(&untitled, ""); err != nil || untitled.Name != "Neue Unterhaltung" {
		t.Fatal("attachment-only message erased conversation title", untitled.Name, err)
	}
	for _, name := range []string{"", ".", "..", "../escape", "a/b", "a\\b", "bad\x00", "bad\n"} {
		if _, err := attachmentFilename(name); err == nil {
			t.Fatal("unsafe filename", name)
		}
	}
	if name, err := attachmentFilename("normal file.png"); err != nil || name != "normal_file.png" {
		t.Fatal(name, err)
	}
	for _, test := range []struct {
		sizes []int64
		valid bool
	}{
		{[]int64{0, MaxAttachmentBytes}, true},
		{[]int64{MaxAttachmentBytes, MaxAttachmentBytes, MaxAttachmentBytes, MaxAttachmentBytes}, true},
		{[]int64{MaxAttachmentBytes, MaxAttachmentBytes, MaxAttachmentBytes, MaxAttachmentBytes, 1}, false},
		{[]int64{MaxAttachmentBytes + 1}, false},
		{[]int64{-1}, false},
	} {
		items := make([]domain.Attachment, len(test.sizes))
		for i, size := range test.sizes {
			items[i].Size = size
		}
		if err := validateAttachmentSizes(items); (err == nil) != test.valid {
			t.Fatal(test, err)
		}
	}
	if _, err := engine.inputAttachments(record, []string{"unknown"}); err == nil {
		t.Fatal("unknown attachment allowed")
	}
	data := []byte("file")
	a := domain.Attachment{ID: "file", AgentID: record.ID, ProjectID: "foreign-project", Name: "file", Size: 4}
	if err := engine.Store.SaveAttachment(a, data); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.inputAttachments(record, []string{a.ID}); err == nil {
		t.Fatal("foreign project allowed")
	}
	if _, err := engine.inputAttachments(record, []string{a.ID, a.ID}); err == nil {
		t.Fatal("duplicate allowed")
	}
	for _, role := range []string{"subagent", "approver"} {
		child := domain.Agent{ID: role, Role: role, ProjectID: record.ProjectID, ParentID: record.ID}
		if err := engine.Store.Save("agent", child.ID, child.ProjectID, child); err != nil {
			t.Fatal(err)
		}
		if _, err := engine.UserAttachmentTarget(child.ID); err == nil {
			t.Fatal("non-main allowed", role)
		}
	}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := engine.UploadAttachment(ctx, record.ID, "cancelled", "file", "application/octet-stream", strings.NewReader("file")); err == nil {
		t.Fatal("cancelled upload accepted")
	}
	// No remote handshake is permitted for oversized bodies.
	large := strings.NewReader(strings.Repeat("x", int(MaxAttachmentBytes)+1))
	ctx, cancel = context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	if _, err := engine.UploadAttachment(ctx, record.ID, "large", "large", "application/octet-stream", large); err == nil || !strings.Contains(err.Error(), "25 MiB") {
		t.Fatal(err)
	}
}
