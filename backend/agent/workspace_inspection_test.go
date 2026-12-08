package agent

import (
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestEmbeddedWorkspaceInspectionConfinesAndBoundsResults(t *testing.T) {
	if runtime.GOOS != "linux" {
		t.Skip("the remote workspace helper runs on Linux")
	}
	python, err := exec.LookPath("python3")
	if err != nil {
		t.Skip("Python is required for embedded helper tests")
	}
	root, outside := t.TempDir(), t.TempDir()
	for file, content := range map[string]string{
		filepath.Join(root, "first.txt"):     "before\nneedle\n" + strings.Repeat("x", 5000) + "\n",
		filepath.Join(outside, "secret.txt"): "outside-needle",
	} {
		if err := os.WriteFile(file, []byte(content), 0600); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.Symlink(outside, filepath.Join(root, "link")); err != nil {
		t.Fatal(err)
	}
	command := exec.Command(python, "-I", "-c", fileOperationScript(workspaceInspectionAction), root)
	command.Stdin = strings.NewReader(`[
		{"action":"read","path":"first.txt","offset":2},
		{"action":"read","path":"link/secret.txt"},
		{"action":"search","path":".","pattern":"needle","glob":"*.txt"}
	]`)
	out, err := command.CombinedOutput()
	if err != nil {
		t.Fatalf("embedded workspace helper: %v: %s", err, out)
	}
	var result struct {
		Items []struct {
			Content   string
			Error     string
			Truncated bool
		}
	}
	if err := decode(string(out), &result); err != nil {
		t.Fatal(err)
	}
	if len(result.Items) != 3 || !strings.HasPrefix(result.Items[0].Content, "needle\n") ||
		!result.Items[0].Truncated || len(result.Items[0].Content) > 4000 ||
		result.Items[1].Error == "" || result.Items[1].Content != "" {
		t.Fatalf("workspace output escaped its path or byte bounds: %s", out)
	}
	search := result.Items[2]
	if search.Error != "ripgrep is unavailable in this sandbox" &&
		(search.Error != "" || !strings.Contains(search.Content, "first.txt:2:needle") || strings.Contains(search.Content, "outside-needle")) {
		t.Fatalf("unexpected scoped search: %+v", search)
	}
}
