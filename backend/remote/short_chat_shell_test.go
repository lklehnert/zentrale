package remote

import (
	"archive/tar"
	"bytes"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestLocalShortChatStageReturnsRecoverableVMError(t *testing.T) {
	directory := t.TempDir()
	script := "#!/bin/sh\nprintf '%s\\n' 'ZENTRALE_VM_RECOVERY_REQUIRED {\"reason\":\"unresponsive\"}'\nexit 75\n"
	if err := os.WriteFile(filepath.Join(directory, "python3"), []byte(script), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", directory+string(os.PathListSeparator)+os.Getenv("PATH"))
	t.Setenv("ZENTRALE_SHORT_CHAT_VM_DIR", directory)
	connection, machine, err := LocalShortChatConnection(strings.Repeat("a", 32))
	if err != nil {
		t.Fatal(err)
	}
	_, err = stageMicroVM(t.Context(), connection, machine, Execution{ProjectID: "shortchat-fixture"})
	var recovery *VMRecoveryRequired
	if !errors.As(err, &recovery) || recovery.Reason != "unresponsive" {
		t.Fatalf("local runner lost its recovery status: %v", err)
	}
}

func TestShortChatShellIsolatesWorkspacesAndRestoresAttachments(t *testing.T) {
	if runtime.GOOS != "linux" || os.Getenv("ZENTRALE_CODEX_INTEGRATION") == "" {
		t.Skip("requires Linux with unprivileged user namespaces and Bubblewrap")
	}
	bwrap, err := exec.LookPath("bwrap")
	if err != nil {
		t.Skip("Bubblewrap is unavailable")
	}
	t.Setenv("ZENTRALE_SHORT_CHAT_VM_DIR", t.TempDir())
	connection, _, err := LocalShortChatConnection(strings.Repeat("d", 32))
	if err != nil {
		t.Fatal(err)
	}
	scope := "shortchat-" + strings.Repeat("e", 56)
	workspace, err := ShortChatWorkspacePath(connection, scope)
	if err != nil {
		t.Fatal(err)
	}
	chat := "chat-" + strings.Repeat("a", 64)
	sibling := "chat-" + strings.Repeat("b", 64)
	if err := os.MkdirAll(filepath.Join(workspace, sibling), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(workspace, sibling, "private.txt"), []byte("other chat"), 0600); err != nil {
		t.Fatal(err)
	}
	var archive bytes.Buffer
	contents := "fixture attachment"
	writer := tar.NewWriter(&archive)
	if err := writer.WriteHeader(&tar.Header{Name: "test/source.txt", Mode: 0600, Size: int64(len(contents))}); err != nil {
		t.Fatal(err)
	}
	if _, err := writer.Write([]byte(contents)); err != nil {
		t.Fatal(err)
	}
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}

	run := func(chat, script string, withAttachment bool) ShortChatShellResult {
		t.Helper()
		source := filepath.Join(t.TempDir(), "script")
		if err := os.WriteFile(source, []byte(script), 0600); err != nil {
			t.Fatal(err)
		}
		fd, err := os.Open(source)
		if err != nil {
			t.Fatal(err)
		}
		defer fd.Close()
		command := strings.NewReplacer(
			"/usr/bin/bwrap", Quote(bwrap),
			ManagedGuestWorkspace+"/"+chat, filepath.Join(workspace, chat),
		).Replace(shortChatShellCommand(chat, withAttachment))
		process := exec.CommandContext(t.Context(), "/bin/sh", "-c", command)
		process.ExtraFiles = []*os.File{fd}
		process.Env = append(os.Environ(), "ZENTRALE_SHORT_CHAT_SCRIPT_FD=3")
		if withAttachment {
			process.Stdin = &archive
		}
		output, err := process.CombinedOutput()
		if err != nil {
			t.Fatalf("isolated shell failed: %v\n%s", err, output)
		}
		result, err := readShortChatShellResult(string(output))
		if err != nil {
			t.Fatal(err)
		}
		return result
	}
	endpoint := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { _, _ = w.Write([]byte("reachable")) }))
	defer endpoint.Close()
	probe := run(chat, `python3 -c 'import urllib.request; print(urllib.request.urlopen("`+endpoint.URL+`",timeout=3).read().decode())'`, false)
	if probe.ExitCode != 0 || strings.TrimSpace(probe.Output) != "reachable" {
		t.Fatalf("guest network unavailable: %+v", probe)
	}
	first := run(chat, "cat /tmp/attachments/test/source.txt > result.txt", true)
	if first.ExitCode != 0 {
		t.Fatalf("attachment was not restored: %+v", first)
	}
	second := run(chat, "test ! -e ../"+sibling+"/private.txt && test ! -e /tmp/attachments/test/source.txt && cat result.txt", false)
	if second.ExitCode != 0 || second.Output != contents {
		t.Fatalf("unexpected view of the persistent workspace: %+v", second)
	}
	branch := "chat-" + strings.Repeat("c", 64)
	if err := CopyShortChatDirectory(t.Context(), connection, scope, chat, branch); err != nil {
		t.Fatal(err)
	}
	changed := run(branch, "cat result.txt && echo changed > result.txt", false)
	original := run(chat, "cat result.txt", false)
	if changed.ExitCode != 0 || changed.Output != contents || original.ExitCode != 0 || original.Output != contents {
		t.Fatalf("fork did not isolate the working files: branch=%+v original=%+v", changed, original)
	}
}
