package remote

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestDisposableWorkspace(t *testing.T) {
	t.Setenv("ZENTRALE_SHORT_CHAT_VM_DIR", t.TempDir())
	conn, machine, err := LocalShortChatConnection(strings.Repeat("a", 32))
	if err != nil {
		t.Fatal(err)
	}
	original := conn.localShortChatRoot
	if _, _, _, err := disposableConnection(conn, machine, "/proc"); err == nil {
		t.Fatal("accepted non-tmpfs root")
	}
	conn, _, cleanup, err := disposableConnection(conn, machine, "/dev/shm")
	if err != nil {
		t.Fatal(err)
	}
	defer cleanup()
	scope := "shortchat-" + strings.Repeat("b", 56)
	path, err := ShortChatWorkspacePath(conn, scope)
	if err != nil {
		t.Fatal(err)
	}
	scratch := conn.ProjectTemporaryDirectory(scope)
	if err := prepareShortChatWorkspace(t.Context(), conn, path, scratch); err != nil {
		t.Fatal(err)
	}
	if conn.privateBaseCache != filepath.Join(original, "runtime") {
		t.Fatal("bad base cache")
	}
	for _, dir := range []string{path, scratch} {
		if !strings.HasPrefix(dir, conn.localShortChatRoot+"/") {
			t.Fatal("outside session", dir)
		}
		if err := os.WriteFile(filepath.Join(dir, "marker"), []byte("private"), 0600); err != nil {
			t.Fatal(err)
		}
	}
	cleanup()
	for _, dir := range []string{conn.localShortChatRoot, original} {
		if _, err := os.Stat(dir); !os.IsNotExist(err) {
			t.Fatal(dir, err)
		}
	}
}
