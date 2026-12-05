package agent

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

func TestExactSandboxReadReusesOnlyTheReviewedEvidenceInOneTurn(t *testing.T) {
	var captures, version atomic.Int32
	reviews := 0
	provider := providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		reviews++
		if !strings.Contains(JSON(request.Messages), "sha256") {
			t.Error("the file review omitted the complete snapshot digest")
		}
		return providers.Result{Text: `{"allowed":true,"reason":"Scoped file read","blanket":false}`}, nil
	})
	shell := shellPeerHandler("/bin/sh", os.Environ())
	engine, record, project := executionTestEngine(t, provider, func(command string, stdin io.Reader, stdout, stderr io.Writer) int {
		if !strings.Contains(command, "systemd-run --user --scope") || !strings.Contains(command, "def read_file(filename") {
			return shell(command, stdin, stdout, stderr)
		}
		captures.Add(1)
		content := fmt.Sprintf("contents %d", version.Load())
		fmt.Fprintln(stdout, JSON(map[string]string{
			"path": "checked.txt", "content": content, "sha256": fmt.Sprintf("%x", sha256.Sum256([]byte(content))),
		}))
		return 0
	})
	machine, err := engine.Remote.Connector.Machine(project.MachineIDs[0])
	if err != nil {
		t.Fatal(err)
	}
	machine.Sandbox = remote.SandboxBubblewrap
	if err := engine.Store.Save("machine", machine.ID, "", machine); err != nil {
		t.Fatal(err)
	}
	ctx := withToolFeedback(t.Context())
	call := providers.Call{Name: "read_file", Arguments: map[string]any{"path": "checked.txt"}}
	read := func(ctx context.Context, wantVersion, wantReviews, wantCaptures int) {
		t.Helper()
		result, err := engine.dispatch(ctx, record, call)
		if err != nil || !strings.Contains(JSON(result), fmt.Sprintf("contents %d", wantVersion)) ||
			reviews != wantReviews || captures.Load() != int32(wantCaptures) {
			t.Fatal("unexpected evidence, captures or model reviews", result, captures.Load(), reviews, err)
		}
	}
	read(ctx, 0, 1, 1)
	read(ctx, 0, 1, 2)
	version.Add(1)
	read(ctx, 1, 2, 3)
	engine.invalidateProjectGrants(record.ProjectID)
	read(ctx, 1, 3, 4)
	read(withToolFeedback(t.Context()), 1, 4, 5)
}

func TestWorkspaceInspectionBatchesApprovalAndWithholdsDeniedResults(t *testing.T) {
	var captures atomic.Int32
	reviews := 0
	allowed := false
	var revised atomic.Bool
	expectedPaths := []string{"a.txt", "b.txt"}
	provider := providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		reviews++
		prompt := JSON(request.Messages)
		if !strings.Contains(prompt, "snapshotSha256") || strings.Contains(prompt, "private file contents") {
			t.Error("review must bind the captured result without copying file contents")
		}
		for _, path := range expectedPaths {
			if !strings.Contains(prompt, path) {
				t.Errorf("review omitted %s", path)
			}
		}
		if len(expectedPaths) == 1 && strings.Contains(prompt, "b.txt") {
			t.Error("the unchanged observation was sent for another review")
		}
		return providers.Result{Text: fmt.Sprintf(`{"allowed":%t,"reason":"denied","blanket":false}`, allowed)}, nil
	})
	shell := shellPeerHandler("/bin/sh", os.Environ())
	engine, record, project := executionTestEngine(t, provider, func(command string, stdin io.Reader, stdout, stderr io.Writer) int {
		if !strings.Contains(command, "systemd-run --user --scope") || !strings.Contains(command, "inspect_workspace requires") {
			return shell(command, stdin, stdout, stderr)
		}
		captures.Add(1)
		if strings.Contains(command, "--share-net") {
			t.Error("workspace inspection requested network access")
		}
		var items []workspaceInspectionItem
		if err := json.NewDecoder(stdin).Decode(&items); err != nil {
			t.Errorf("capture: %v", err)
			return 1
		}
		results := make([]map[string]string, 0, len(items))
		for _, item := range items {
			content := "second file contents"
			if item.Path == "a.txt" {
				content = "private file contents"
				if revised.Load() {
					content += " changed"
				}
			}
			results = append(results, map[string]string{"path": item.Path, "content": content})
		}
		fmt.Fprintln(stdout, JSON(map[string]any{"items": results}))
		return 0
	})
	machine, err := engine.Remote.Connector.Machine(project.MachineIDs[0])
	if err != nil {
		t.Fatal(err)
	}
	machine.Sandbox = remote.SandboxBubblewrap
	if err := engine.Store.Save("machine", machine.ID, "", machine); err != nil {
		t.Fatal(err)
	}

	batch := `{"items":[{"action":"read","path":"a.txt"},{"action":"read","path":"b.txt"}]}`
	ctx := withToolFeedback(t.Context())
	for _, invalid := range []string{
		`{"items":[{"action":"read","path":"../outside"}]}`,
		`{"items":[{"action":"exec","path":"."}]}`,
		`{"items":[{"action":"search","pattern":"x","network":true}]}`,
	} {
		_, err := engine.dispatch(context.Background(), record, providers.Call{
			Name: "harness", Arguments: map[string]any{"action": workspaceInspectionAction, "arguments": invalid},
		})
		if err == nil {
			t.Fatal("invalid inspection reached the capture or approval path")
		}
	}
	if captures.Load() != 0 || reviews != 0 {
		t.Fatal("invalid inspection did work", captures.Load(), reviews)
	}

	call := providers.Call{Name: "harness", Arguments: map[string]any{"action": workspaceInspectionAction, "arguments": batch}}
	if result, err := engine.dispatch(ctx, record, call); result != nil || err == nil || reviews != 1 || captures.Load() != 1 {
		t.Fatal("denied batch returned data or used more than one capture and review", result, err, reviews, captures.Load())
	}

	allowed = true
	call = codeModeCall(workspaceInspectionAction, map[string]any{"items": []map[string]any{
		{"action": "read", "path": "a.txt"}, {"action": "read", "path": "b.txt"},
	}})
	result, err := engine.dispatch(ctx, record, call)
	if err != nil || !strings.Contains(JSON(result), "second file contents") || reviews != 2 || captures.Load() != 2 {
		t.Fatal("approved batch did not return both captured results with one review", result, err, reviews, captures.Load())
	}

	single := providers.Call{Name: workspaceInspectionAction, Arguments: map[string]any{"items": []map[string]any{{"action": "read", "path": "a.txt"}}}}
	if result, err = engine.dispatch(ctx, record, single); err != nil || !strings.Contains(JSON(result), "already reviewed") || reviews != 2 || captures.Load() != 3 {
		t.Fatal("the native tool should reuse the same observation from inside a batch", result, err, reviews, captures.Load())
	}

	revised.Store(true)
	expectedPaths = []string{"a.txt"}
	allowed = false
	if result, err = engine.dispatch(ctx, record, call); err == nil || result != nil || reviews != 3 {
		t.Fatal("a changed observation must be reviewed before any result is returned", result, err, reviews)
	}
	allowed = true
	if result, err = engine.dispatch(ctx, record, call); err != nil || !strings.Contains(JSON(result), "contents changed") || reviews != 4 {
		t.Fatal("a previously denied snapshot must be reviewed again", result, err, reviews)
	}

	engine.invalidateProjectGrants(record.ProjectID)
	expectedPaths = []string{"a.txt", "b.txt"}
	if result, err = engine.dispatch(ctx, record, call); err != nil || reviews != 5 {
		t.Fatal("new user instructions must require both observations to be reviewed again", result, err, reviews)
	}
}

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
