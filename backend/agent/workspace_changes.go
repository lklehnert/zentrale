package agent

import (
	"context"
	"crypto/sha256"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"path"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

//go:embed scripts/workspace_changes.py
var workspaceChangesScript string

type WorkspaceChangedFile struct {
	Path       string              `json:"path"`
	Status     string              `json:"status"`
	Repository string              `json:"repository"`
	Stats      *WorkspaceDiffStats `json:"stats,omitempty"`
}

type WorkspaceDiffStats struct {
	Added   int  `json:"added"`
	Removed int  `json:"removed"`
	Binary  bool `json:"binary,omitempty"`
}

type WorkspaceRepository struct {
	Path       string `json:"path"`
	Branch     string `json:"branch"`
	Revision   string `json:"revision"`
	PushTarget string `json:"pushTarget"`
	CanPush    bool   `json:"canPush"`
}

type WorkspaceGitRequest struct {
	Path       string `json:"path"`
	Selected   string `json:"selected,omitempty"`
	Action     string `json:"action"`
	Repository string `json:"repository"`
	Revision   string `json:"revision"`
	Message    string `json:"message"`
}

type WorkspaceChanges struct {
	Files        []WorkspaceChangedFile `json:"files"`
	Repositories []WorkspaceRepository  `json:"repositories"`
	Truncated    bool                   `json:"truncated"`
	Diff         *domain.FileChange     `json:"diff"`
	Diffs        []*domain.FileChange   `json:"diffs,omitempty"`
	Error        string                 `json:"error,omitempty"`
}

// Read the actual worktree on its bound machine, without preparing sources or
// creating a task worktree. Git runs inside the existing project VM boundary.
func (engine *Engine) WorkspaceChanges(ctx context.Context, agentID string, request WorkspaceGitRequest) (WorkspaceChanges, error) {
	var result WorkspaceChanges
	if !validGitReviewPath(request.Path) || !validGitReviewPath(request.Selected) || !validGitReviewPath(request.Repository) {
		return result, errors.New("invalid Git path")
	}
	if request.Action != "" {
		if request.Action != "commit" && request.Action != "push" {
			return result, errors.New("invalid Git action")
		}
		if request.Path != "" || request.Repository == "" || len(request.Revision) != 64 {
			return result, errors.New("invalid Git action target")
		}
		if request.Action == "commit" && (strings.TrimSpace(request.Message) == "" ||
			len(request.Message) > 4000 || strings.ContainsRune(request.Message, 0)) {
			return result, errors.New("enter a commit message of up to 4000 bytes")
		}
	}
	var record domain.Agent
	if err := engine.Store.Load("agent", agentID, &record); err != nil ||
		record.ProjectID == "" || record.Role == "approver" {
		return result, errors.New("project workspace is unavailable")
	}
	if err := engine.projectEnvironmentAvailable(record.ProjectID); err != nil {
		return result, err
	}
	var project domain.Project
	if err := engine.Store.Load("project", record.ProjectID, &project); err != nil {
		return result, err
	}
	machineID := workspaceMachineID(record, project)
	directory, err := engine.Remote.KnownProjectDirectory(project, machineID)
	if err != nil || directory == "" || machineID == "" {
		return result, errors.New("project workspace has not been prepared")
	}
	machine, err := engine.Remote.Connector.Machine(machineID)
	if err != nil {
		return result, err
	}
	if !remote.BuiltInMicroVMTarget(machine) {
		return result, errors.New("reading the working tree requires a managed project VM")
	}

	root, repositories := ".", map[string]bool{".": false}
	sources, err := engine.listAll("source", &project.ID, "name", "projectRoot", "readOnly")
	if err != nil {
		return result, err
	}
	if record.TaskWorktreeID != "" {
		if !remote.ValidID(record.TaskWorktreeID) {
			return result, errors.New("invalid worktree identity")
		}
		root = remote.TaskWorktreePath(record.TaskWorktreeID)
	}
	for _, source := range sources {
		name := stringArg(source, "name")
		if boolArg(source, "projectRoot") {
			name = "."
		}
		if name == "" || !validGitReviewPath(name) {
			continue
		}
		if root == "." {
			repositories[name] = boolArg(source, "readOnly")
		} else if name == taskCheckoutPath(project) {
			repositories["."] = boolArg(source, "readOnly")
		}
	}

	ctx, cancel := context.WithTimeout(ctx, 90*time.Second)
	defer cancel()
	release := engine.useEnvironment(agentID)
	defer release()
	connection, err := engine.Remote.Connector.Dial(ctx, machineID)
	if err != nil {
		return result, fmt.Errorf("connect to the project workspace: %w", err)
	}
	defer connection.Close()

	machine.StorageMounts, err = engine.Remote.KnownStorageMounts(project, machine)
	if err != nil {
		return result, err
	}
	harness := "python3 -I -c " + remote.Quote(workspaceChangesScript) + " " +
		remote.Quote(root) + " " + remote.Quote(JSON(repositories)) + " " + remote.Quote(JSON(request))
	guest := "exec " + harness
	if request.Action == "" {
		// The Fedora guest launcher supports user namespaces. The tooling
		// chroot cannot start the read-only Bubblewrap sandbox.
		guest = sideExecutorCommand(remote.ManagedGuestWorkspace, harness)
	}
	if request.Action == "commit" {
		identity, err := engine.ProjectCommitIdentity(project)
		if err != nil {
			return result, err
		}
		guest = remote.WithCommitIdentity(guest, identity)
	}
	command, _, err := engine.sandboxWithRecovery(ctx, connection, machine, remote.Execution{
		AgentID: agentID, ProjectID: project.ID, Workspace: directory,
		VMCommand: guest, Network: request.Action == "push",
	}, false)
	if err != nil {
		return result, err
	}
	raw, err := remote.Run(ctx, connection, command)
	if err != nil {
		return result, err
	}
	if err := json.Unmarshal([]byte(raw), &result); err != nil {
		return result, errors.New("invalid working tree response")
	}
	now := time.Now().UTC()
	for _, diff := range append(result.Diffs, result.Diff) {
		if diff == nil {
			continue
		}
		diff.ID = fmt.Sprintf("worktree-%x", sha256.Sum256([]byte(JSON(diff))))
		diff.AgentID = record.ID
		diff.CreatedAt = now
	}
	return result, nil
}

func validGitReviewPath(value string) bool {
	if value == "" {
		return true
	}
	return len(value) <= 4096 && !strings.ContainsRune(value, 0) && !path.IsAbs(value) &&
		path.Clean(value) == value && value != ".." && !strings.HasPrefix(value, "../")
}
