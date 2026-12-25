package agent

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

func TestTerminalPreparationSharesOwnerAndHoldsBusyUntilDisconnect(t *testing.T) {
	shell := shellPeerHandler("/bin/sh", os.Environ())
	engine, main, project, _ := managedWorkspaceEngine(t, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		if strings.Contains(command, "ZENTRALE_EDITOR_READY") {
			t.Error("terminal installed VS Code")
		}
		return shell(command, input, stdout, stderr)
	})
	child := seedLegacyChild(t, engine, main, "Worker")
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	entered := make(chan struct{})
	done := make(chan error, 1)
	go func() {
		_, err := engine.withEditorEnvironment(ctx, project.ID, child.ID, func(ctx context.Context, connection *remote.Connection, machine domain.Machine, resolved domain.Project, target remote.EditorTarget) (domain.EditorSession, error) {
			if target.AgentID != child.ID || resolved.Directory == "" || target.TemporaryDirectory != engine.environmentTemporaryDirectory(remote.EditorScopeID(project.ID, "")) {
				t.Errorf("wrong environment: %+v %+v", resolved, target)
			}
			close(entered)
			<-ctx.Done()
			return domain.EditorSession{}, ctx.Err()
		})
		done <- err
	}()
	select {
	case <-entered:
	case err := <-done:
		t.Fatal(err)
	case <-time.After(10 * time.Second):
		t.Fatal("preparation stalled")
	}
	if !engine.environmentBusy(map[string]bool{main.ID: true}, main.MachineID) {
		t.Fatal("open terminal not busy")
	}
	engine.mu.Lock()
	if engine.editorPreparing[project.ID] != 1 || engine.preparing[remote.EditorScopeID(project.ID, "")] != 1 {
		t.Error("missing lifecycle holds")
	}
	engine.mu.Unlock()
	if _, err := engine.manageVM(context.Background(), nil, domain.Machine{ID: main.MachineID}, "reset", remote.Execution{AgentID: main.ID}); err == nil {
		t.Error("reset accepted during terminal")
	}
	cancel()
	select {
	case <-done:
	case <-time.After(5 * time.Second):
		t.Fatal("disconnect leaked preparation")
	}
	engine.mu.Lock()
	defer engine.mu.Unlock()
	if engine.editorPreparing[project.ID] != 0 || engine.preparing[remote.EditorScopeID(project.ID, "")] != 0 {
		t.Error("activity leaked")
	}
}

func TestTerminalRealPTYDisconnectReleasesActivity(t *testing.T) {
	t.Setenv("SHELL", "/bin/sh")
	engine, main, project, _ := managedWorkspaceEngine(t)
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	entered := make(chan struct{})
	done := make(chan error, 1)
	go func() {
		done <- engine.Terminal(ctx, project.ID, main.ID, 80, 24, func(ctx context.Context, terminal *remote.Terminal) error {
			if err := terminal.Input([]byte("printf 'terminal-session-ok\\n'\n")); err != nil {
				return err
			}
			buffer := make([]byte, 4096)
			var output strings.Builder
			for !strings.Contains(output.String(), "terminal-session-ok\r\n") {
				count, err := terminal.Read(buffer)
				output.Write(buffer[:count])
				if err != nil {
					return err
				}
			}
			close(entered)
			<-ctx.Done()
			return ctx.Err()
		})
	}()
	select {
	case <-entered:
	case err := <-done:
		t.Fatal(err)
	case <-ctx.Done():
		t.Fatal(ctx.Err())
	}
	cancel()
	select {
	case <-done:
	case <-time.After(5 * time.Second):
		t.Fatal("PTY disconnect leaked")
	}
	engine.mu.Lock()
	defer engine.mu.Unlock()
	if engine.preparing[remote.EditorScopeID(project.ID, "")] != 0 || engine.editorPreparing[project.ID] != 0 {
		t.Fatal("terminal activity leaked")
	}
}

func TestTerminalSurvivesAgentConnectionRelease(t *testing.T) {
	t.Setenv("SHELL", "/bin/sh")
	engine, main, project, _ := managedWorkspaceEngine(t)
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	entered := make(chan struct{})
	released := make(chan struct{})
	done := make(chan error, 1)
	go func() {
		done <- engine.Terminal(ctx, project.ID, main.ID, 80, 24, func(ctx context.Context, terminal *remote.Terminal) error {
			close(entered)
			select {
			case <-released:
			case <-ctx.Done():
				return ctx.Err()
			}
			// Match the output, not the PTY's echo of the command itself.
			if err := terminal.Input([]byte("printf 'retained-%s\\n' 'pty-ok'\n")); err != nil {
				return err
			}
			var output strings.Builder
			buffer := make([]byte, 4096)
			for !strings.Contains(output.String(), "retained-pty-ok\r\n") {
				count, err := terminal.Read(buffer)
				output.Write(buffer[:count])
				if err != nil {
					return fmt.Errorf("read PTY output %q: %w", output.String(), err)
				}
			}
			return nil
		})
	}()
	select {
	case <-entered:
	case err := <-done:
		t.Fatalf("terminal failed before opening: %v", err)
	case <-ctx.Done():
		t.Fatal(ctx.Err())
	}
	entry := engine.connectionEntry(main.ID)
	entry.mutex.Lock()
	cached := entry.connection != nil
	entry.mutex.Unlock()
	if !cached {
		t.Fatal("test requires an agent-cached connection")
	}
	// Agent turns and cache expiry must not own the open terminal's lifetime.
	engine.releaseConnection(main.ID)
	if !engine.environmentBusy(map[string]bool{main.ID: true}, main.MachineID) {
		t.Error("cache release dropped the terminal's environment activity")
	}
	close(released)
	select {
	case err := <-done:
		if err != nil {
			t.Fatalf("cache release interrupted the terminal: %v", err)
		}
	case <-ctx.Done():
		t.Fatal("terminal stopped responding after agent connection release")
	}
}

func TestChatTerminalOnlyLocksStartupAndRetainsWorkspaceUntilClose(t *testing.T) {
	engine, _, project := vmExecutionTestEngine(t, nil, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		command = strings.ReplaceAll(command, `'"'"'`, `'`)
		switch {
		case strings.Contains(command, "short-chat workspace is not a private directory"):
			return 0
		case strings.Contains(command, " 'stage'"):
			var request struct {
				Execution struct {
					Command, ProjectID, ShortChatScript string
					Network, ProtocolIO, GuestRoot      bool
				}
			}
			if err := json.NewDecoder(input).Decode(&request); err != nil {
				t.Error(err)
				return 1
			}
			e := request.Execution
			if !strings.HasPrefix(e.ProjectID, "shortchat-") || !e.Network || !e.ProtocolIO || e.GuestRoot || e.ShortChatScript != "" || !strings.Contains(e.Command, "--bind . /home/zentrale/project") || !strings.Contains(e.Command, "--protocol") {
				t.Error("terminal did not use the isolated conversation relay")
				return 1
			}
			fmt.Fprintln(stdout, "/tmp/test-vm/session/requests/0123456789abcdef0123456789abcdef")
		case strings.Contains(command, " 'run'"):
			decoder := json.NewDecoder(input)
			var size struct{ Cols, Rows int }
			if err := decoder.Decode(&size); err != nil || size.Cols != 80 || size.Rows != 25 {
				t.Error("wrong geometry", size, err)
				return 1
			}
			io.WriteString(stdout, "\x00ZENTRALE_TERMINAL_READY\n")
			var frame struct {
				Type string
				Data []byte
			}
			if err := decoder.Decode(&frame); err != nil || frame.Type != "input" {
				t.Error("input failed", err)
				return 1
			}
			stdout.Write(frame.Data)
			io.Copy(io.Discard, input)
		default:
			t.Error("unexpected host operation")
			return 1
		}
		return 0
	})
	owner := addTestChatUser(t, engine, "shell-owner")
	chat := createTestShortChat(t, engine, owner)
	if _, err := engine.SaveShortChatSettings(ShortChatSettings{VMTarget: "machine:" + project.MachineIDs[0]}); err != nil {
		t.Fatal(err)
	}
	scope, _ := engine.shortChatWorkspace(chat)
	op := engine.shortChatOperation(scope)
	target, err := engine.ChatWorkspaceTarget(owner, chat.ID)
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 12*time.Second)
	defer cancel()
	err = engine.ChatTerminal(ctx, target, 80, 25, func(ctx context.Context, terminal *remote.Terminal) error {
		boot, stop := context.WithTimeout(ctx, time.Second)
		defer stop()
		if err := op.Lock(boot); err != nil {
			t.Fatal("terminal blocked other chats", err)
		}
		op.Unlock()
		if busy, err := engine.AgentRemovalBusy(chat.ID); err != nil || !busy || op.terminals.Load() != 1 {
			t.Fatal("missing terminal hold", err)
		}
		if err := engine.SetConversationVPN(owner, chat.ID, true); err == nil {
			t.Fatal("changed VPN with active PTY")
		}
		if err := terminal.Input([]byte("test")); err != nil {
			return err
		}
		b := make([]byte, 4)
		if _, err := io.ReadFull(terminal, b); err != nil || string(b) != "test" {
			t.Fatal("remote session did not survive startup", err)
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	if busy, err := engine.AgentRemovalBusy(chat.ID); err != nil || busy || op.terminals.Load() != 0 {
		t.Fatal("activity leaked", err)
	}
	if err := engine.SetConversationVPN(owner, chat.ID, true); err != nil {
		t.Fatal(err)
	}
	engine.acquireVPN = nil
	deny := func(context.Context, *remote.Terminal) error { t.Fatal("unexpected session"); return nil }
	if err := engine.ChatTerminal(ctx, target, 80, 25, deny); err == nil {
		t.Fatal("stale policy accepted")
	}
	target, err = engine.ChatWorkspaceTarget(owner, chat.ID)
	if err != nil {
		t.Fatal(err)
	}
	if err := engine.ChatTerminal(ctx, target, 80, 25, deny); !errors.Is(err, ErrVPNRequired) {
		t.Fatal(err)
	}
}
