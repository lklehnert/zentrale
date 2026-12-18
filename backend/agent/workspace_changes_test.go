package agent

import (
	"encoding/json"
	"fmt"
	"io"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/remote"
)

func TestWorkspaceChangesReadsExistingTaskWorktreeInsideVM(t *testing.T) {
	engine, record, project := vmExecutionTestEngine(t, nil, func(command string, input io.Reader, stdout, stderr io.Writer) int {
		command = strings.ReplaceAll(command, `'"'"'`, `'`)
		switch {
		case strings.Contains(command, " 'stage'"):
			var data struct {
				Execution struct {
					Command string
					Network bool
					Tooling bool
				}
			}
			if err := json.NewDecoder(input).Decode(&data); err != nil {
				t.Error(err)
				return 1
			}
			guest := data.Execution
			if guest.Tooling || guest.Network ||
				!strings.Contains(guest.Command, "--ro-bind /home/zentrale/project /home/zentrale/project") ||
				!strings.Contains(guest.Command, "Inspect and update the selected Git working tree") ||
				!strings.Contains(guest.Command, remote.TaskWorktreePath("my-task")) ||
				strings.Contains(guest.Command, "worktree add") {
				t.Error("workspace inspection must use the existing task with read-only mounts in the Fedora guest")
				return 1
			}
			fmt.Fprintln(stdout, "/tmp/test-vm/session/requests/0123456789abcdef0123456789abcdef")
		case strings.Contains(command, " 'run'"):
			fmt.Fprint(stdout, `{"files":[{"path":"notes.txt","status":"??","stats":{"added":4,"removed":0}}],"truncated":false}`)
		case strings.Contains(command, " 'stop'"):
			_, _ = io.Copy(io.Discard, input)
			fmt.Fprint(stdout, `{}`)
		default:
			return 1
		}
		return 0
	})
	record.MachineID, record.TaskWorktreeID = project.MachineIDs[0], "my-task"
	if err := engine.saveAgent(record); err != nil {
		t.Fatal(err)
	}
	result, err := engine.WorkspaceChanges(t.Context(), record.ID, WorkspaceGitRequest{})
	if err != nil || len(result.Files) != 1 || result.Files[0].Path != "notes.txt" || result.Truncated {
		t.Fatalf("worktree inspection: %+v, %v", result, err)
	}
	if stats := result.Files[0].Stats; stats == nil || stats.Added != 4 || stats.Removed != 0 || stats.Binary {
		t.Fatalf("worktree line counts: %+v", stats)
	}
}
