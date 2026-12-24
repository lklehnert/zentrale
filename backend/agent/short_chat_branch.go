package agent

import (
	"context"
	"errors"
	"log/slog"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

// The caller holds the owner's VM operation lock. Only an existing, unexpired
// placement can supply files. A fork never starts or extends the life of a VM.
func (engine *Engine) copyShortChatWorkspace(ctx context.Context, source domain.Agent, branchID, messageID string) error {
	if err := engine.verifyShortChatVMOwner(source); err != nil {
		return err
	}
	settings, err := engine.chatExecution(source)
	if err != nil {
		return err
	}
	cutoff := time.Now().Add(-time.Duration(settings.VMLifetimeDays) * shortChatDay)
	expired, err := engine.Store.ShortChatVMExpired(vmAccount(source), cutoff)
	if err != nil || expired {
		return err
	}
	machineID, poolID := settings.executionTarget()
	placement, pinned, err := engine.loadShortChatPlacement(vmAccount(source), machineID, poolID)
	if err != nil || !pinned {
		return err
	}

	// Reject foreign or invalid branch points before doing any remote work.
	var point domain.Message
	if engine.Store.LoadFields("message", messageID, &point, []string{"agentId", "role"}) != nil || point.AgentID != source.ID || point.Role != "user" {
		return errors.New("choose a user message from this conversation")
	}
	connection, _, err := engine.dialShortChatVM(ctx, placement.MemberID, vmAccount(source))
	if err != nil {
		return errors.New("could not connect to the short-chat workspace to copy it")
	}
	defer connection.Close()

	// Reserve cleanup before writing files. Publishing the branch cancels it
	// in the same transaction, so cancellation and crashes leave no live fork.
	cleanup := map[string]string{"id": branchID, "ownerId": vmAccount(source), "memberId": placement.MemberID}
	if err := engine.Store.Save("short_chat_cleanup", branchID, "", cleanup); err != nil {
		return err
	}
	scope, directory := engine.shortChatWorkspace(source)
	_, destination := engine.shortChatWorkspace(domain.Agent{ID: branchID, ChatOwnerID: vmAccount(source)})
	if err := remote.CopyShortChatDirectory(ctx, connection, scope, directory, destination); err != nil {
		slog.Warn("could not copy short-chat workspace", "agent", source.ID, "error", err)
		return errors.New("could not copy the short-chat workspace")
	}
	return nil
}
