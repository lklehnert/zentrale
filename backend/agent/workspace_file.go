package agent

import (
	"bufio"
	"context"
	"errors"
	"io"
	"path"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

var (
	ErrWorkspaceFileNotFound = errors.New("file not found in project workspace")
	ErrWorkspaceFileTooLarge = errors.New("file exceeds the transfer limit")
)

// ReadWorkspaceFile streams a file from the project's existing host-backed
// exports on the conversation's assigned machine.
func (engine *Engine) ReadWorkspaceFile(ctx context.Context, projectID, agentID, filename string, limit int64, send func(string, int64, io.Reader) error) error {
	if filename == "" || len(filename) > 4096 {
		return ErrWorkspaceFileNotFound
	}
	var record domain.Agent
	if err := engine.Store.Load("agent", agentID, &record); err != nil || record.ProjectID != projectID || record.Role == "approver" {
		return ErrWorkspaceFileNotFound
	}
	var project domain.Project
	if err := engine.Store.Load("project", projectID, &project); err != nil {
		return err
	}
	if err := engine.projectEnvironmentAvailable(projectID); err != nil {
		return err
	}
	machineID := workspaceMachineID(record, project)
	if machineID == "" {
		return ErrWorkspaceFileNotFound
	}
	scratch := strings.HasPrefix(filename, remote.ManagedGuestTemporaryDirectory+"/")
	directory := remote.ManagedGuestTemporaryDirectory
	if !scratch {
		var err error
		directory, err = engine.Remote.KnownProjectDirectory(project, machineID)
		if err != nil {
			return err
		}
	}
	relative, err := remote.WorkspaceRelative(directory, filename)
	if err != nil || relative == "." {
		return ErrWorkspaceFileNotFound
	}
	ctx, cancel := context.WithTimeout(ctx, 10*time.Minute)
	defer cancel()
	stop := context.AfterFunc(engine.ctx, cancel)
	defer stop()
	connection, err := engine.Remote.Connector.Dial(ctx, machineID)
	if err != nil {
		return err
	}
	defer connection.Close()
	command := remote.WorkspaceFileCommand(path.Clean(directory), relative, limit)
	if scratch {
		command = connection.ProjectScratchFileCommand(projectID, relative, limit)
	}
	return streamWorkspaceFile(ctx, connection, command, limit, func(size int64, stream io.Reader) error {
		return send(path.Base(relative), size, stream)
	})
}

func workspaceMachineID(record domain.Agent, project domain.Project) string {
	id := record.MachineID
	if id == "" && len(project.MachineIDs) == 1 {
		id = project.MachineIDs[0]
	}
	pool, _, pooled := strings.Cut(id, "/")
	if slices.Contains(project.MachineIDs, id) || pooled && slices.Contains(project.PoolIDs, pool) {
		return id
	}
	return ""
}

func streamWorkspaceFile(ctx context.Context, connection *remote.Connection, command string, limit int64, send func(int64, io.Reader) error) error {
	process, err := remote.StartProcess(ctx, connection, command)
	if err != nil {
		return err
	}
	defer process.Close()
	stream := bufio.NewReaderSize(process, 4096)
	header, err := stream.ReadSlice('\n')
	if err != nil {
		return err
	}
	switch line := strings.TrimSuffix(string(header), "\n"); line {
	case "missing":
		return ErrWorkspaceFileNotFound
	case "too_large":
		return ErrWorkspaceFileTooLarge
	default:
		size, err := strconv.ParseInt(line, 10, 64)
		if err != nil || size < 0 || size > limit {
			return errors.New("invalid workspace file response")
		}
		return send(size, io.LimitReader(stream, size))
	}
}
