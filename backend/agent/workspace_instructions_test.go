package agent

import (
	"context"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"runtime"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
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
	if err := os.MkdirAll(filepath.Join(root, ".agents", "skills", "fixture"), 0700); err != nil {
		t.Fatal(err)
	}
	for file, content := range map[string]string{
		filepath.Join(root, "AGENTS.md"):                                "fallback root guide",
		filepath.Join(root, "AGENTS.override.md"):                       "selected root guide",
		filepath.Join(root, "src", "AGENTS.md"):                         "selected nested guide",
		filepath.Join(root, "src", "test", "AGENTS.md"):                 strings.Repeat("界", 200),
		filepath.Join(outside, "AGENTS.md"):                             "private outside text",
		filepath.Join(outside, "SKILL.md"):                              "---\nname: outside\ndescription: inaccessible\n---\n",
		filepath.Join(root, ".agents", "skills", "fixture", "SKILL.md"): "---\nname: fixture\ndescription: >\n  Verify the report.\n---\nFULL_RECIPE_BODY\n",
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
	if err := os.Symlink(outside, filepath.Join(root, ".agents", "skills", "outside")); err != nil {
		t.Fatal(err)
	}
	read := func(directory string) string {
		t.Helper()
		cmd := exec.CommandContext(t.Context(), python, "-I", "-c", fileOperationScript(workspaceInstructionsAction), root, ".", directory)
		cmd.Stdin = strings.NewReader(`{"maxBytes":150,"includeSkills":true}`)
		output, err := cmd.CombinedOutput()
		if err != nil {
			t.Fatalf("embedded workspace instructions helper: %v: %s", err, output)
		}
		return string(output)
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
	if result := read("link"); !strings.Contains(result, `"complete": false`) ||
		!strings.Contains(result, `"unavailableDirectory": "link"`) || strings.Contains(result, "private outside text") {
		t.Fatal("instruction discovery escaped the workspace", result)
	}
	if result := read("../"); !strings.Contains(result, `"_toolError"`) {
		t.Fatal("traversal was not rejected by the remote helper", result)
	}
	if result := read("."); !strings.Contains(result, ".agents/skills/fixture/SKILL.md") ||
		!strings.Contains(result, "Verify the report.") || strings.Contains(result, "FULL_RECIPE_BODY") ||
		strings.Contains(result, "inaccessible") {
		t.Fatal("skill discovery omitted metadata, exposed the recipe or followed a symlink", result)
	}
}

func TestWorkspaceInstructionsAreLoadedOnceAtTheProjectPromptBoundary(t *testing.T) {
	const guidance = "Run the smallest matching test before broader verification."
	var reads, turns atomic.Int32
	var first domain.Message
	provider := providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		switch turns.Add(1) {
		case 1:
			first = request.Messages[0]
			if first.Role != "context" || !strings.Contains(first.Content, guidance) ||
				strings.Contains(request.System, guidance) || !strings.Contains(first.Content, ".agents/skills/smoke/SKILL.md") ||
				strings.Contains(first.Content, "EXTRA_YAML") {
				t.Error("repository guidance is missing or treated as system instructions")
			}
			return responseCalls(providers.Call{ID: "state", Name: "get_goal"}), nil
		case 2:
			if !reflect.DeepEqual(request.Messages[0], first) {
				t.Error("unchanged workspace instructions changed the provider prefix")
			}
			return providers.Result{Text: "Checked the task."}, nil
		default:
			t.Error("unexpected inference")
			return providers.Result{Text: "Done."}, nil
		}
	})
	shell := shellPeerHandler("/bin/sh", os.Environ())
	engine, record, project := executionTestEngine(t, provider, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		if strings.Contains(command, "systemd-run --user --scope") && strings.Contains(command, "clear-project-git") {
			// This fixture has no Git source and no systemd user bus.
			return 0
		}
		if strings.Contains(command, "systemd-run --user --scope") &&
			strings.Contains(command, "Read only local instructions on the path from the workspace") {
			reads.Add(1)
			if strings.Contains(command, "--share-net") {
				t.Error("reading repository instructions requested network access")
			}
			fmt.Fprintln(stdout, JSON(map[string]any{
				"documents": []map[string]any{{"path": "AGENTS.md", "text": guidance}}, "complete": true,
				"skills": []map[string]string{{"path": ".agents/skills/smoke/SKILL.md", "frontMatter": "name: smoke\ndescription: >\n  Smoke-test the report.\nextra: EXTRA_YAML"}},
			}))
			return 0
		}
		return shell(command, input, stdout, stderr)
	})
	machine, err := engine.Remote.Connector.Machine(project.MachineIDs[0])
	if err != nil {
		t.Fatal(err)
	}
	machine.Sandbox = remote.SandboxBubblewrap
	if err := engine.Store.Save("machine", machine.ID, "", machine); err != nil {
		t.Fatal(err)
	}
	if err := engine.Prompt(record.ID, "Check the task."); err != nil {
		t.Fatal(err)
	}
	if final := waitForAgent(t, engine, record.ID); final.Status != "idle" || reads.Load() != 1 || turns.Load() != 2 {
		t.Fatal("workspace guidance did not persist across tool rounds", final, reads.Load(), turns.Load())
	}
}
