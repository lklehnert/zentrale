package agent

import (
	"context"
	"errors"
	"io"
	"path"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

var errShortChatFileNotFound = errors.New("regular file not found in this chat's code workspace")

// A direct preview uses the same pinned directory as the delivery tool.
// It never stores the bytes in the transcript or provisions a VM.
func (engine *Engine) ReadChatFile(ctx context.Context, target WorkspaceTarget, filename string, limit int64, send func(string, int64, io.Reader) error) error {
	relative, err := shortChatDeliveryPath(filename)
	if err != nil {
		return ErrWorkspaceFileNotFound
	}
	return engine.withChatWorkspace(target, func(chat domain.Agent) error {
		return engine.readChatFile(ctx, chat, relative, target.target, limit, func(size int64, stream io.Reader) error {
			return send(path.Base(relative), size, stream)
		})
	})
}

func (engine *Engine) deliverShortChatFile(ctx context.Context, chat domain.Agent, filename string) (domain.FileDelivery, error) {
	var delivery domain.FileDelivery
	filename, err := shortChatDeliveryPath(filename)
	if err != nil {
		return delivery, err
	}

	err = engine.readChatFile(ctx, chat, filename, "", MaxAttachmentBytes, func(size int64, stream io.Reader) error {
		id := domain.DeliveredAttachmentPrefix + NewID()
		attachment, err := engine.uploadAttachment(ctx, chat.ID, id, path.Base(filename), size, stream)
		if err != nil {
			return err
		}
		delivery = attachment.Delivery()
		return nil
	})

	switch {
	case err == nil, errors.Is(err, ErrWorkspaceFileTooLarge):
		return delivery, err
	case errors.Is(err, ErrWorkspaceFileNotFound):
		return delivery, errShortChatFileNotFound
	case ctx.Err() != nil:
		return delivery, ctx.Err()
	default:
		// Host diagnostics may contain absolute paths, which the tool must
		// never expose as workspace paths or URLs.
		return delivery, errors.New("could not read and store the generated file")
	}
}

// Read exactly one regular file from the existing placement. Include the
// chat directory in the descriptor walk to reject a swapped root symlink.
func (engine *Engine) readChatFile(ctx context.Context, chat domain.Agent, filename, expectedTarget string, limit int64, send func(int64, io.Reader) error) error {
	if err := engine.verifyShortChatVMOwner(chat); err != nil {
		return err
	}

	ctx, cancel := context.WithTimeout(ctx, 90*time.Second)
	defer cancel()
	stop := context.AfterFunc(engine.ctx, cancel)
	defer stop()

	scope, chatDirectory := engine.shortChatWorkspace(chat)
	operation := engine.shortChatOperation(scope)
	if err := operation.Lock(ctx); err != nil {
		return err
	}
	defer operation.Unlock()

	if err := engine.verifyShortChatVMOwner(chat); err != nil {
		return err
	}

	settings, err := engine.chatExecution(chat)
	if err != nil || !settings.enabled() || (expectedTarget != "" && settings.VMTarget != expectedTarget) {
		return errors.New("short-chat execution is disabled")
	}

	if err := engine.expireShortChatVM(ctx, vmAccount(chat), scope, settings.VMLifetimeDays); err != nil {
		return errors.New("could not retire the expired short-chat VM")
	}
	machineID, poolID := settings.executionTarget()
	placement, pinned, err := engine.loadShortChatPlacement(vmAccount(chat), machineID, poolID)
	if err != nil {
		return err
	}
	if !pinned {
		return ErrWorkspaceFileNotFound
	}

	relative := chatDirectory + "/" + filename
	memberID := placement.MemberID
	connection, _, err := engine.dialShortChatVM(ctx, memberID, vmAccount(chat))
	if err != nil {
		return err
	}
	defer connection.Close()
	workspace, err := remote.ShortChatWorkspacePath(connection, scope)
	if err != nil {
		return err
	}

	if memberID == remote.LocalShortChatMachineID {
		return streamLocalChatFile(workspace, relative, limit, send)
	}
	command := remote.WorkspaceFileCommand(workspace, relative, limit)
	return streamWorkspaceFile(ctx, connection, command, limit, send)
}
