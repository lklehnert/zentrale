package agent

import (
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestWorkspaceInstructionsResolveOverridesWithoutFollowingSymlinks(t *testing.T) {
	if runtime.GOOS != "linux" {
		t.Skip("the remote workspace helper runs on Linux")
	}
	python, err := exec.LookPath("python3")
	if err != nil {
		t.Skip("Python is required for embedded helper tests")
	}
	root, outside := t.TempDir(), t.TempDir()
	if err := os.MkdirAll(filepath.Join(root, "src", "test"), 0700); err != nil {
		t.Fatal(err)
	}
	for file, content := range map[string]string{
		filepath.Join(root, "AGENTS.md"):                "fallback root guide",
		filepath.Join(root, "AGENTS.override.md"):       "selected root guide",
		filepath.Join(root, "src", "AGENTS.md"):         "selected nested guide",
		filepath.Join(root, "src", "test", "AGENTS.md"): strings.Repeat("界", 2000),
		filepath.Join(outside, "AGENTS.md"):             "private outside text",
	} {
		if err := os.WriteFile(file, []byte(content), 0600); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.Symlink(filepath.Join(outside, "AGENTS.md"), filepath.Join(root, "src", "AGENTS.override.md")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(root, "link")); err != nil {
		t.Fatal(err)
	}
	read := func(directory string) string {
		t.Helper()
		cmd := exec.CommandContext(t.Context(), python, "-I", "-c", fileOperationScript(workspaceInspectionAction), root)
		cmd.Stdin = strings.NewReader(JSON([]workspaceInspectionItem{{Action: "instructions", Path: directory}}))
		output, err := cmd.CombinedOutput()
		if err != nil {
			t.Fatalf("embedded workspace instructions helper: %v: %s", err, output)
		}
		var result struct{ Items []map[string]any }
		if err := decode(string(output), &result); err != nil || len(result.Items) != 1 {
			t.Fatalf("unexpected inspection response: %s (%v)", output, err)
		}
		return JSON(result.Items[0])
	}
	output := read("src/test")
	var result struct {
		Documents []struct {
			Path, Text string
			Truncated  bool
		}
		Complete bool
	}
	if err := decode(output, &result); err != nil || len(result.Documents) != 3 ||
		result.Documents[0].Path != "AGENTS.override.md" || result.Documents[1].Path != "src/AGENTS.md" ||
		result.Documents[2].Path != "src/test/AGENTS.md" || !result.Documents[2].Truncated ||
		result.Complete || strings.Contains(output, "private outside text") {
		t.Fatal("instruction hierarchy, provenance or byte budget was lost", output, err)
	}
	if result := read("link"); !strings.Contains(result, `"complete":false`) ||
		!strings.Contains(result, `"unavailableDirectory":"link"`) || strings.Contains(result, "private outside text") {
		t.Fatal("instruction discovery escaped the workspace", result)
	}
	if result := read("../"); !strings.Contains(result, `"error"`) {
		t.Fatal("traversal was not rejected by the remote helper", result)
	}
}
