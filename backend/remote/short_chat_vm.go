package remote

import (
	"context"
	"errors"
	"path/filepath"
	"regexp"

	"github.com/lklehnert/zentrale/domain"
)

var shortChatScopePattern = regexp.MustCompile(`^shortchat-[a-f0-9]{56}$`)
var shortChatDirectoryPattern = regexp.MustCompile(`^chat-[a-f0-9]{64}$`)
var shortChatInstallationPattern = regexp.MustCompile(`^[a-f0-9]{32}$`)

func ShortChatMachine(machine domain.Machine) (domain.Machine, error) {
	return ChatMachineFor(machine, "")
}

func ChatMachineFor(machine domain.Machine, owner string) (domain.Machine, error) {
	if machine.JumpHostOnly || machine.OwnerID != "" && machine.OwnerID != owner {
		return domain.Machine{}, errors.New("shared short chats require a global execution target")
	}
	if machine.MicroVMCommand != "" ||
		(machine.Sandbox != "" && machine.Sandbox != SandboxAutomatic && machine.Sandbox != SandboxMicroVM) {
		return domain.Machine{}, errors.New("short-chat execution requires a managed MicroVM target")
	}

	machine.Sandbox = SandboxMicroVM
	machine.Properties = nil
	machine.GPUDevices = nil
	machine.Storage = nil
	machine.StorageMounts = nil
	machine.QuotaCommand = nil
	return machine, nil
}

// ShortChatPoolMembers applies the same inherited settings as Connector.Machine.
func ShortChatPoolMembers(pool domain.Pool) map[string]bool {
	members := make(map[string]bool, len(pool.Machines))
	for _, candidate := range pool.Machines {
		id := pool.ID + "/" + candidate.ID
		machine := poolMachine(pool, id, candidate)
		_, err := ChatMachineFor(machine, pool.OwnerID)
		members[id] = err == nil && !machine.JumpHostOnly
	}
	return members
}

func StopShortChatVM(ctx context.Context, connection *Connection, machine domain.Machine, scope string) error {
	return shortChatVMLifecycle(ctx, connection, machine, scope, "stop")
}

func shortChatVMLifecycle(ctx context.Context, connection *Connection, machine domain.Machine, scope, action string) error {
	workspace, err := ShortChatWorkspacePath(connection, scope)
	if err != nil {
		return err
	}
	_, err = ManageMicroVM(ctx, connection, machine, action, Execution{
		AgentID: EditorScopeID(scope, ""), ProjectID: scope,
		Workspace:          workspace,
		TemporaryDirectory: connection.ProjectTemporaryDirectory(scope),
	})
	return err
}

// ShortChatWorkspacePath identifies a host-backed workspace without creating
// a directory, allocating a target or starting the guest.
func ShortChatWorkspacePath(connection *Connection, scope string) (string, error) {
	if connection == nil || !shortChatScopePattern.MatchString(scope) ||
		!shortChatInstallationPattern.MatchString(connection.InstallationID()) {
		return "", errors.New("invalid short-chat VM scope")
	}
	if connection.localShortChatRoot != "" {
		return filepath.Join(connection.localShortChatRoot, "workspaces", scope), nil
	}

	return "/tmp/zentrale-" + connection.InstallationID() + "-workspace-" + scope, nil
}
