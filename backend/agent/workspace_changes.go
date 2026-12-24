package agent

import (
	"context"
	"crypto/sha256"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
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

// The API has already checked conversation access. Standalone workspaces
// can only be inspected here. SSH writes require the agent's repository grant.
func (engine *Engine) WorkspaceChanges(ctx context.Context, agentID string, request WorkspaceGitRequest) (WorkspaceChanges, error) {
	var record domain.Agent
	if err := engine.Store.Load("agent", agentID, &record); err != nil || record.ID != agentID || record.Role == "approver" {
		return WorkspaceChanges{}, errors.New("workspace is unavailable")
	}
	if err := request.validate(record.ProjectID != ""); err != nil {
		return WorkspaceChanges{}, err
	}
	ctx, cancel := context.WithTimeout(ctx, 90*time.Second)
	defer cancel()
	release := engine.useEnvironment(agentID)
	defer release()
	if record.ProjectID == "" {
		if record.RequireVPN {
			done, err := engine.protect()
			if err != nil {
				return WorkspaceChanges{}, err
			}
			defer done()
		}
		var raw string
		err := engine.withConversationVM(ctx, record, &shortChatShellTurn{inspect: true}, func(ctx context.Context, connection *remote.Connection, machine domain.Machine, scope, dir string) error {
			var err error
			raw, err = remote.InspectChat(ctx, connection, machine, scope, dir, request.command(".", nil))
			return err
		})
		if err != nil {
			return WorkspaceChanges{}, err
		}
		return readWorkspaceChanges(raw, agentID)
	}
	var result WorkspaceChanges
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

	connection, err := engine.Remote.Connector.Dial(ctx, machineID)
	if err != nil {
		return result, fmt.Errorf("connect to the project workspace: %w", err)
	}
	defer connection.Close()

	machine.StorageMounts, err = engine.Remote.KnownStorageMounts(project, machine)
	if err != nil {
		return result, err
	}
	harness := request.command(root, repositories)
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
	return readWorkspaceChanges(raw, agentID)
}

func (request WorkspaceGitRequest) command(root string, repositories map[string]bool) string {
	return "/usr/bin/python3 -I -c " + remote.Quote(workspaceChangesScript) + " " +
		remote.Quote(root) + " " + remote.Quote(JSON(repositories)) + " " + remote.Quote(JSON(request))
}

func readWorkspaceChanges(raw, agentID string) (WorkspaceChanges, error) {
	var result WorkspaceChanges
	if err := json.Unmarshal([]byte(raw), &result); err != nil {
		return result, errors.New("invalid working tree response")
	}
	now := time.Now().UTC()
	for _, diff := range append(result.Diffs, result.Diff) {
		if diff == nil {
			continue
		}
		diff.ID = fmt.Sprintf("worktree-%x", sha256.Sum256([]byte(JSON(diff))))
		diff.AgentID = agentID
		diff.CreatedAt = now
	}
	return result, nil
}
