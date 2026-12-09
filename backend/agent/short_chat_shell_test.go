package agent

import (
	"archive/tar"
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"slices"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/lklehnert/zentrale/providers"
)

func TestCodexStartsShortChatVMOnlyForAnActualCommand(t *testing.T) {
	const payload = "private fixture attachment"
	const script = "cat /tmp/attachments/source/source.txt > result.txt && printf fixture-complete"
	const runTool = "mcp__workspace__run_code"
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
				!strings.Contains(execution.Command, "/usr/bin/bwrap --unshare-all") ||
				!strings.Contains(execution.Command, "--bind . /home/zentrale/project") ||
				execution.GuestRoot || execution.Network || !execution.ProtocolIO {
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
			if err != nil || header.Name != "source/source.txt" || string(content) != payload {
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
			if !strings.Contains(last.Content, "fixture-complete") {
				t.Errorf("Codex did not receive shell output: %s", last.Content)
			}
			return providers.Result{Text: "Done."}, nil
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
			"command": script, "attachmentIds": []string{"source"},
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
	var placement shortChatVMPlacement
	if err := engine.Store.Load(shortChatVMKind, owner, &placement); !errors.Is(err, sql.ErrNoRows) || stages.Load() != 0 {
		t.Fatalf("text-only reply allocated a VM: %+v, %v", placement, err)
	}
	if _, err := engine.uploadAttachment(t.Context(), chat.ID, "source", "source.txt", int64(len(payload)), strings.NewReader(payload)); err != nil {
		t.Fatal(err)
	}
	prompt("Run the command that prepares the attached fixture.")
	resumed, err := engine.Store.CodexThread(chat.ID)
	if err != nil || thread.ThreadID != resumed.ThreadID || stages.Load() != 1 || runs.Load() != 1 || reviews.Load() == 0 {
		t.Fatalf("unexpected resumed VM execution: %v, stages=%d runs=%d reviews=%d", err, stages.Load(), runs.Load(), reviews.Load())
	}
	if err := engine.Store.Load(shortChatVMKind, owner, &placement); err != nil || placement.Stopped ||
		placement.MemberID != project.MachineIDs[0] || placement.UsedAt.IsZero() {
		t.Fatalf("shell did not save its VM placement: %+v, %v", placement, err)
	}
}
