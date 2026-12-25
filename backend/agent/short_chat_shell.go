package agent

import (
	"archive/tar"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

const shortChatShellTool = "run_code"

var errShortChatVMUnavailable = errors.New("the short-chat MicroVM is unavailable for this turn; report the current result using existing files and wait for a new user message before running more commands")

// Access is serialized by the short-chat owner's VM operation lock.
type shortChatShellTurn struct {
	inspect           bool
	recoveryAttempted bool
	unavailable       bool
}

func shortChatShellTools() []providers.Tool {
	return []providers.Tool{{
		Name: shortChatShellTool,
		Description: "Run a shell script in this short chat's isolated MicroVM when execution is needed. The first call starts the VM. Use its network when needed for downloads and package installs. Keep secrets and private data out of requests. " +
			"The working directory persists across calls. Save files for the user there and use deliver_file to attach them. " +
			"Selected attachments are available for this call under /tmp/attachments/<id>/<filename>.",
		Schema: objectSchema(map[string]any{
			"command":       textProperty("Shell script to execute in this chat's workspace"),
			"attachmentIds": map[string]any{"type": "array", "items": map[string]any{"type": "string"}},
		}, "command"),
	}, {
		Name:        domain.DeliverFileTool,
		Description: "Attach a requested file from this short chat's workspace. The path is relative to the working directory. Limit: 25 MiB.",
		Schema:      objectSchema(map[string]any{"path": textProperty("File path relative to this chat's workspace")}, "path"),
	}}
}

func (engine *Engine) runShortChatShell(request context.Context, chat domain.Agent, turn *shortChatShellTurn, args map[string]any) (result remote.ShortChatShellResult, failure error) {
	command := stringArg(args, "command")
	if strings.TrimSpace(command) == "" || len(command) > 32768 || strings.ContainsRune(command, 0) {
		return result, errors.New("provide a shell script of 1–32768 bytes without NUL")
	}
	if err := engine.verifyShortChatVMOwner(chat); err != nil {
		return result, err
	}
	var selected struct{ AttachmentIDs []string }
	encoded, err := json.Marshal(args)
	if err != nil || json.Unmarshal(encoded, &selected) != nil {
		return result, errors.New("attachmentIds must be an array of attachment IDs")
	}
	attachments, err := engine.inputAttachments(chat, selected.AttachmentIDs)
	if err != nil {
		return result, err
	}

	failure = engine.withConversationVM(request, chat, turn, func(ctx context.Context, connection *remote.Connection, machine domain.Machine, scope, directory string) error {
		var input io.Reader
		if len(attachments) != 0 {
			reader, writer := io.Pipe()
			defer reader.Close()
			input = reader
			go func() {
				_ = writer.CloseWithError(engine.writeShortChatAttachments(writer, chat.ID, attachments))
			}()
		}
		result, err = remote.RunShortChatShell(ctx, connection, machine, scope, directory, command, input)
		var recovery *remote.VMRecoveryRequired
		if !turn.recoveryAttempted && engine.shortChatOperation(scope).terminals.Load() == 0 && errors.As(err, &recovery) && recovery.Reason == "unresponsive" && ctx.Err() == nil {
			// stage reported that the guest had no attached jobs. Retry only this
			// unstaged invocation, keeping its input and the VM's workspace intact.
			turn.recoveryAttempted = true
			remote.ReportStartupPhase(ctx, "recovering_sandbox")
			stop, cancel := context.WithTimeout(ctx, 20*time.Second)
			stopErr := remote.StopShortChatVM(stop, connection, machine, scope)
			cancel()
			if stopErr == nil {
				result, err = remote.RunShortChatShell(ctx, connection, machine, scope, directory, command, input)
			} else {
				err = fmt.Errorf("stop unresponsive short-chat MicroVM: %w", stopErr)
			}
		}
		if err != nil {
			if request.Err() != nil {
				return request.Err()
			}
			slog.Warn("short-chat MicroVM shell failed", "chat", chat.ID, "error", err)
			if errors.Is(err, remote.ErrShortChatShellTimeout) {
				return err
			}
			return errShortChatVMUnavailable
		}
		result.Output, _ = outputPreview(result.Output, 8192)
		return nil
	})
	return result, failure
}

type workspaceAction func(context.Context, *remote.Connection, domain.Machine, string, string) error

func (engine *Engine) withConversationVM(request context.Context, chat domain.Agent, turn *shortChatShellTurn, run workspaceAction) (failure error) {
	ctx, cancel := context.WithTimeout(request, 5*time.Minute)
	defer cancel()
	if turn == nil {
		turn = &shortChatShellTurn{}
	} else if !turn.inspect {
		ctx = remote.WithStartupProgress(ctx, func(phase string) {
			_ = engine.setToolRunPhase(ctx, chat.ID, phase)
		})
	}
	scope, directory := engine.shortChatWorkspace(chat)
	operation := engine.shortChatOperation(scope)
	remote.ReportStartupPhase(ctx, "waiting_runtime")
	if err := operation.Lock(ctx); err != nil {
		return err
	}
	defer operation.Unlock()
	if turn.unavailable {
		return errShortChatVMUnavailable
	}
	defer func() {
		if errors.Is(failure, errShortChatVMUnavailable) {
			turn.unavailable = true
		}
	}()
	if err := engine.verifyShortChatVMOwner(chat); err != nil {
		return err
	}
	settings, err := engine.chatExecution(chat)
	if err != nil {
		return err
	}
	machineID, poolID := settings.executionTarget()
	if (machineID == "") == (poolID == "") {
		return errors.New("short-chat execution requires one configured machine or pool")
	}
	if err := engine.expireShortChatVM(ctx, vmAccount(chat), scope, settings.VMLifetimeDays); err != nil {
		slog.Warn("short-chat MicroVM expiration failed", "chat", chat.ID, "error", err)
		return errShortChatVMUnavailable
	}
	placement, pinned, err := engine.loadShortChatPlacement(vmAccount(chat), machineID, poolID)
	if err != nil {
		return err
	}

	if turn.inspect && !pinned {
		return errors.New("no existing workspace for this conversation")
	}
	remote.ReportStartupPhase(ctx, "connecting")
	var connection *remote.Connection
	var machine domain.Machine
	owner := ""
	if chat.ExecutionTarget != "" {
		owner = chat.ChatOwnerID
	}
	if machineID == remote.LocalShortChatMachineID {
		connection, machine, err = remote.LocalShortChatConnection(engine.installationID)
	} else {
		connection, machine, err = engine.Remote.ConnectChat(ctx, owner, scope, machineID, poolID, placement.MemberID)
		defer engine.Remote.Release(scope)
	}
	if err != nil {
		if request.Err() != nil {
			return request.Err()
		}
		slog.Warn("short-chat MicroVM connection failed", "chat", chat.ID, "error", err)
		return errShortChatVMUnavailable
	}
	defer connection.Close()
	machine, err = remote.ChatMachineFor(machine, owner)
	if err != nil {
		return err
	}
	placement = shortChatVMPlacement{
		TargetMachineID: machineID, TargetPoolID: poolID, MemberID: machine.ID, UsedAt: time.Now().UTC(),
	}
	if err := engine.reserveChatWorkspace(chat, machine, placement); err != nil {
		return err
	}
	defer func() {
		placement.UsedAt = time.Now().UTC()
		if err := engine.Store.Save(shortChatVMKind, vmAccount(chat), "", placement); err != nil {
			slog.Warn("update short-chat VM activity", "error", err)
		}
	}()

	return run(ctx, connection, machine, scope, directory)
}

func chatTunnel(connection *remote.Connection, machine domain.Machine, scope, directory string) sshTunnel {
	return func(ctx context.Context, command string, network bool) (*remote.Process, error) {
		return remote.StartChatProtocol(ctx, connection, machine, scope, directory, command, network)
	}
}

func (engine *Engine) conversationGit(request context.Context, chat domain.Agent, turn *shortChatShellTurn, args map[string]any) (string, error) {
	var output string
	err := engine.withConversationVM(request, chat, turn, func(ctx context.Context, connection *remote.Connection, machine domain.Machine, scope, directory string) error {
		tunnel := chatTunnel(connection, machine, scope, directory)
		var err error
		output, err = engine.runAgentGit(ctx, chat, tunnel, args)
		return err
	})
	return output, err
}

func (engine *Engine) writeShortChatAttachments(output io.Writer, chatID string, attachments []domain.Attachment) error {
	archive := tar.NewWriter(output)
	for _, attachment := range attachments {
		name, err := attachmentFilename(attachment.Name)
		if err != nil || !validInputID(attachment.ID) {
			return errors.New("invalid chat attachment name or ID")
		}
		_, data, err := engine.Store.Attachment(chatID, attachment.ID)
		if err != nil || int64(len(data)) != attachment.Size {
			return errors.New("chat attachment is unavailable")
		}
		if err := archive.WriteHeader(&tar.Header{Name: attachment.ID + "/" + name, Mode: 0600, Size: attachment.Size}); err != nil {
			return err
		}
		if _, err := archive.Write(data); err != nil {
			return err
		}
	}
	return archive.Close()
}

// Recheck after the SSH handshake. A removal racing the first command
// must see both the placement and the chat directory, or neither.
func (engine *Engine) reserveChatWorkspace(chat domain.Agent, machine domain.Machine, placement shortChatVMPlacement) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if err := engine.verifyShortChatVMOwner(chat); err != nil {
		return err
	}
	settings, err := engine.chatExecution(chat)
	if err != nil {
		return err
	}
	if m, p := settings.executionTarget(); m != placement.TargetMachineID || p != placement.TargetPoolID {
		return errors.New("execution target changed during connection")
	}
	if machine.ID != remote.LocalShortChatMachineID {
		current, err := engine.Remote.Connector.Machine(machine.ID)
		if err != nil || changedChatHost(machine, current) {
			return errors.New("workspace host changed during connection")
		}
	}
	return engine.recordChatWorkspace(chat, placement)
}

func (engine *Engine) recordChatWorkspace(chat domain.Agent, placement shortChatVMPlacement) error {
	account := vmAccount(chat)
	writes := []datastore.ResourceWrite{{Kind: shortChatVMKind, ID: account, Value: placement}}
	if chat.ExecutionTarget != "" {
		key := account + ":" + chat.ID
		receipt := map[string]string{"id": key, "ownerId": account, "chatId": chat.ID, "memberId": placement.MemberID}
		writes = append(writes, datastore.ResourceWrite{Kind: "chat_workspace", ID: key, Parent: chat.ID, Value: receipt})
	}
	return engine.Store.SaveResources(writes)
}
