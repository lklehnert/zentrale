package agent

import (
	"archive/tar"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestCodexStartsShortChatVMOnlyForAnActualCommand(t *testing.T) {
	const payload = "%PDF-1.7\x00\xff private fixture attachment"
	const script = "cat /tmp/attachments/delivered-*/source.pdf > result.pdf && printf fixture-complete"
	const runTool = "mcp__workspace__run_code"
	const downloadTool = "mcp__fileshares__" + domain.ShareDownloadTool
	const downloadPrompt = "Download the fixture document from share "
	const commandPrompt = "Run the command with attachment "
	var stages, runs, reviews atomic.Int32
	engine, _, project := vmExecutionTestEngine(t, nil, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		command = strings.ReplaceAll(command, `'"'"'`, `'`)
		switch {
		case strings.Contains(command, "short-chat workspace is not a private directory"):
			return 0
		case strings.Contains(command, " 'stage'"):
			var request struct {
				Execution struct {
					Command, ProjectID, ShortChatScript string
					GuestRoot, Network, ProtocolIO      bool
				}
			}
			if err := json.NewDecoder(input).Decode(&request); err != nil {
				t.Error(err)
				return 1
			}
			execution := request.Execution
			if execution.ShortChatScript != script || !strings.HasPrefix(execution.ProjectID, "shortchat-") ||
				!strings.Contains(execution.Command, "/usr/bin/bwrap --unshare-all --share-net") ||
				!strings.Contains(execution.Command, "--bind . /home/zentrale/project") ||
				execution.GuestRoot || !execution.Network || !execution.ProtocolIO {
				t.Errorf("unsafe or unexpected VM invocation: %+v", execution)
				return 1
			}
			stages.Add(1)
			fmt.Fprintln(stdout, "/tmp/test-vm/session/requests/0123456789abcdef0123456789abcdef")
		case strings.Contains(command, " 'run'"):
			reader := tar.NewReader(input)
			header, err := reader.Next()
			if err != nil {
				t.Error(err)
				return 1
			}
			content, err := io.ReadAll(reader)
			if err != nil || !strings.HasPrefix(header.Name, domain.DeliveredAttachmentPrefix) ||
				!strings.HasSuffix(header.Name, "/source.pdf") || string(content) != payload {
				t.Errorf("wrong staged attachment: %q, %q, %v", header.Name, content, err)
				return 1
			}
			runs.Add(1)
			fmt.Fprintln(stdout, "fixture-complete\nZENTRALE_SHORT_CHAT_EXIT 0")
		default:
			t.Error("unexpected remote operation during short chat")
			return 1
		}
		return 0
	})
	owner := addTestChatUser(t, engine, "shell-owner")
	chat := createTestShortChat(t, engine, owner)
	useCodexTestProvider(t, engine, providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		last := request.Messages[len(request.Messages)-1]
		if last.Content == "Say hello." {
			return providers.Result{Text: "Hello."}, nil
		}
		if last.Role == "tool" {
			if strings.Contains(last.Content, "source.pdf") && strings.Contains(last.Content, "downloadUrl") {
				return providers.Result{Text: "Downloaded."}, nil
			}
			if !strings.Contains(last.Content, "fixture-complete") {
				t.Errorf("Codex did not receive shell output: %s", last.Content)
			}
			return providers.Result{Text: "Done."}, nil
		}
		if shareID, ok := strings.CutPrefix(last.Content, downloadPrompt); ok {
			if !slices.ContainsFunc(request.Tools, func(tool providers.Tool) bool { return tool.Name == downloadTool }) {
				t.Error("the resumed thread did not receive the share download tool")
				return providers.Result{Text: "Download unavailable."}, nil
			}
			return responseCalls(providers.Call{ID: "download-fixture", Name: downloadTool, Arguments: map[string]any{
				"shareId": shareID, "path": "source.pdf",
			}}), nil
		}
		advertised := slices.ContainsFunc(request.Tools, func(tool providers.Tool) bool { return tool.Name == runTool })
		if !advertised && strings.Contains(request.System, "user_authorization") {
			reviews.Add(1)
			return providers.Result{Text: `{"risk_level":"low","user_authorization":"high","outcome":"allow","rationale":"The user requested this fixture command."}`}, nil
		}
		if !advertised || stages.Load() != 0 || runs.Load() != 0 {
			t.Error("the VM was touched before Codex requested an available shell tool")
		}
		if last.Content == "Say hello again without running code." {
			return providers.Result{Text: "Hello again."}, nil
		}
		return responseCalls(providers.Call{ID: "run-fixture", Name: runTool, Arguments: map[string]any{
			"command": script, "attachmentIds": []string{strings.TrimPrefix(last.Content, commandPrompt)},
		}}), nil
	}))
	prompt := func(text string) {
		t.Helper()
		if err := engine.Prompt(chat.ID, text); err != nil {
			t.Fatal(err)
		}
		if record := waitForAgent(t, engine, chat.ID); record.Status != "idle" {
			t.Fatal(record.Error)
		}
	}
	prompt("Say hello.")
	thread, err := engine.Store.CodexThread(chat.ID)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := engine.SaveShortChatSettings(ShortChatSettings{VMTarget: "machine:" + project.MachineIDs[0]}); err != nil {
		t.Fatal(err)
	}
	prompt("Say hello again without running code.")
	shareServer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case r.Method == "PROPFIND" && (r.URL.Path == "/" || r.URL.Path == "/source.pdf"):
			resource := ""
			if r.URL.Path == "/" {
				resource = "<d:collection/>"
			}
			w.WriteHeader(http.StatusMultiStatus)
			fmt.Fprintf(w, `<d:multistatus xmlns:d="DAV:"><d:response><d:href>%s</d:href><d:propstat><d:status>HTTP/1.1 200 OK</d:status><d:prop><d:resourcetype>%s</d:resourcetype></d:prop></d:propstat></d:response></d:multistatus>`, r.URL.Path, resource)
		case r.Method == http.MethodGet && r.URL.Path == "/source.pdf":
			fmt.Fprint(w, payload)
		default:
			http.NotFound(w, r)
		}
	}))
	t.Cleanup(shareServer.Close)
	share, err := engine.SaveFileShare(FileShareConfig{Name: "Documents", Protocol: "webdav", Endpoint: shareServer.URL, Root: "/"}, nil)
	if err != nil {
		t.Fatal(err)
	}
	prompt(downloadPrompt + share.ID)
	var attachmentID string
	for _, message := range readBranchMessages(t, engine, chat.ID) {
		if message.ToolName == domain.ShareDownloadTool && len(message.Attachments) == 1 {
			assertDeliveredFile(t, engine, chat.ID, "source.pdf", payload, message)
			attachmentID = message.Attachments[0].ID
		}
	}
	if attachmentID == "" {
		t.Fatal("original was not attached to the resumed chat")
	}
	var placement shortChatVMPlacement
	if err := engine.Store.Load(shortChatVMKind, owner, &placement); !errors.Is(err, sql.ErrNoRows) || stages.Load() != 0 {
		t.Fatalf("share download or text reply allocated a VM: %+v, %v", placement, err)
	}
	// A conversation can override the default without a project record. Both
	// discovery and execution enforce the live grants on this existing thread.
	target := "machine:" + project.MachineIDs[0]
	if _, err := engine.SaveShortChatSettings(ShortChatSettings{VMTarget: "disabled"}); err != nil {
		t.Fatal(err)
	}
	if err := engine.Store.SetSetting("project_targets:"+owner, JSON([]string{target})); err != nil {
		t.Fatal(err)
	}
	if err := engine.SetConversationTarget(owner, chat.ID, target); err != nil {
		t.Fatal(err)
	}
	chat.ExecutionTarget = target
	prompt(commandPrompt + attachmentID)
	resumed, err := engine.Store.CodexThread(chat.ID)
	if err != nil || thread.ThreadID != resumed.ThreadID || stages.Load() != 1 || runs.Load() != 1 || reviews.Load() == 0 {
		t.Fatalf("unexpected resumed VM execution: %v, stages=%d runs=%d reviews=%d", err, stages.Load(), runs.Load(), reviews.Load())
	}
	if err := engine.Store.Load(shortChatVMKind, vmAccount(chat), &placement); err != nil || placement.Stopped ||
		placement.MemberID != project.MachineIDs[0] || placement.UsedAt.IsZero() {
		t.Fatalf("shell did not save its VM placement: %+v, %v", placement, err)
	}
	if err := engine.Store.SetSetting("project_targets:"+owner, "[]"); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.runShortChatShell(t.Context(), chat, &shortChatShellTurn{}, map[string]any{"command": "echo denied"}); err == nil || stages.Load() != 1 {
		t.Fatal("revoked machine remained accessible", err)
	}
}

func TestShortChatVMRecoversBeforeRunningAndStopsRetryingAfterAnInfrastructureFailure(t *testing.T) {
	var stages, stops, runs atomic.Int32
	engine, _, project := vmExecutionTestEngine(t, nil, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		command = strings.ReplaceAll(command, `'"'"'`, `'`)
		switch {
		case strings.Contains(command, "short-chat workspace is not a private directory"):
		case strings.Contains(command, " 'stage'"):
			switch stages.Add(1) {
			case 1:
				fmt.Fprintln(stdout, `ZENTRALE_VM_RECOVERY_REQUIRED {"reason":"unresponsive"}`)
				return 75
			case 3:
				fmt.Fprintln(stdout, `ZENTRALE_VM_RECOVERY_REQUIRED {"reason":"guest_busy"}`)
				return 75
			default:
				fmt.Fprintln(stdout, "/tmp/test-vm/session/requests/0123456789abcdef0123456789abcdef")
			}
		case strings.Contains(command, " 'stop'"):
			stops.Add(1)
			fmt.Fprintln(stdout, `{"action":"stop","projectFilesPreserved":true}`)
		case strings.Contains(command, " 'run'"):
			runs.Add(1)
			fmt.Fprintln(stdout, "fixture-complete\nZENTRALE_SHORT_CHAT_EXIT 0")
		default:
			t.Error("unexpected remote operation during short chat")
			return 1
		}
		return 0
	})
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "shell-recovery-owner"))
	if _, err := engine.SaveShortChatSettings(ShortChatSettings{VMTarget: "machine:" + project.MachineIDs[0]}); err != nil {
		t.Fatal(err)
	}
	args := map[string]any{"command": "printf fixture-complete"}
	turn := &shortChatShellTurn{}
	result, err := engine.runShortChatShell(t.Context(), chat, turn, args)
	if err != nil || result.Output != "fixture-complete" || stages.Load() != 2 || stops.Load() != 1 || runs.Load() != 1 {
		t.Fatalf("stage was not recovered before the only invocation: %+v, %v, stages=%d stops=%d runs=%d", result, err, stages.Load(), stops.Load(), runs.Load())
	}
	for range 2 {
		if _, err := engine.runShortChatShell(t.Context(), chat, turn, args); !errors.Is(err, errShortChatVMUnavailable) {
			t.Fatalf("expected an unavailable VM for the rest of the turn, got %v", err)
		}
	}
	if stages.Load() != 3 || stops.Load() != 1 || runs.Load() != 1 {
		t.Fatalf("a busy guest was stopped or accessed again: stages=%d stops=%d runs=%d", stages.Load(), stops.Load(), runs.Load())
	}
	if _, err := engine.runShortChatShell(t.Context(), chat, &shortChatShellTurn{}, args); err != nil || runs.Load() != 2 {
		t.Fatalf("a new turn could not use the workspace: %v", err)
	}
}

func TestCancelledToolCannotPublishAnActivePhase(t *testing.T) {
	engine, record := testEngine(t, nil)
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	if err := engine.setToolRunPhase(ctx, record.ID, shortChatShellTool); err != nil {
		t.Fatal(err)
	}
	cancel()
	if err := engine.Stop(record.ID); err != nil {
		t.Fatal(err)
	}
	if err := engine.setToolRunPhase(ctx, record.ID, "model"); !errors.Is(err, context.Canceled) {
		t.Fatalf("unexpected result from late tool callback: %v", err)
	}
	if phase := engine.RunState(record.ID).Phase; phase != "stopped" {
		t.Fatalf("tool completion overwrote the stopped phase: %s", phase)
	}
}
