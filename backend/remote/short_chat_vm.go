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

// Only the original pool member can supply an existing chat workspace.
func chatPoolCandidates(pool domain.Pool, pinned string) []machineCandidate {
	var eligible []machineCandidate
	for _, c := range poolCandidates(pool) {
		if pinned != "" && pinned != c.id {
			continue
		}
		if _, err := ChatMachineFor(poolMachine(pool, c.id, *c.configured), pool.OwnerID); err == nil {
			eligible = append(eligible, c)
		}
	}
	return eligible
}

func ChatPoolAvailable(pool domain.Pool) bool {
	return len(chatPoolCandidates(pool, "")) != 0
}

// ConnectChat takes one authorized target. Pool leases, host trust, timeout
// handling and availability probing are shared with all remote execution.
func (manager *Manager) ConnectChat(ctx context.Context, owner, lease, machineID, poolID, pinned string) (*Connection, domain.Machine, error) {
	if (machineID == "") == (poolID == "") {
		return nil, domain.Machine{}, errors.New("select one machine or pool")
	}
	candidates := []machineCandidate{{id: machineID}}
	if poolID != "" {
		var pool domain.Pool
		if err := manager.Connector.Store.Load("pool", poolID, &pool); err != nil {
			return nil, domain.Machine{}, err
		}
		if pool.ID != poolID || pool.OwnerID != "" && pool.OwnerID != owner {
			return nil, domain.Machine{}, errors.New("pool unavailable")
		}
		candidates = chatPoolCandidates(pool, pinned)
	} else {
		machine, err := manager.Connector.Machine(machineID)
		if err != nil {
			return nil, domain.Machine{}, err
		}
		if _, err := ChatMachineFor(machine, owner); err != nil {
			return nil, domain.Machine{}, err
		}
		if pinned != "" && pinned != machineID {
			return nil, domain.Machine{}, errors.New("chat workspace on a different machine")
		}
	}
	return manager.connectCandidates(ctx, candidates, lease, pinned, false)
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
