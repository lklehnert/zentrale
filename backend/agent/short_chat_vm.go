package agent

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"errors"
	"log/slog"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

const shortChatVMKind = "short_chat_vm_placement"

type shortChatVMPlacement struct {
	TargetMachineID string    `json:"targetMachineId"`
	TargetPoolID    string    `json:"targetPoolId"`
	MemberID        string    `json:"memberId"`
	UsedAt          time.Time `json:"usedAt"`
	Stopped         bool      `json:"stopped"`
}

const shortChatVMIdleTime = 3 * time.Minute

func (engine *Engine) shortChatOperation(scope string) *vmOperation {
	entry, _ := engine.vmOperations.LoadOrStore(scope, &vmOperation{gate: make(chan struct{}, 1)})
	return entry.(*vmOperation)
}

func (engine *Engine) reconcileShortChatVMs(ctx context.Context) {
	settings, err := engine.ShortChatSettings()
	if err != nil {
		return
	}
	owners, err := engine.Store.ShortChatVMOwners()
	if err != nil {
		return
	}

	for _, ownerID := range owners {
		scope, _ := engine.shortChatWorkspace(domain.Agent{ChatOwnerID: ownerID})
		operation := engine.shortChatOperation(scope)
		select {
		case operation.gate <- struct{}{}:
			if err := engine.expireShortChatVM(ctx, ownerID, scope, settings.VMLifetimeDays); err == nil {
				engine.stopIdleShortChatVM(ctx, ownerID, scope)
			} else {
				slog.Warn("could not retire an expired short-chat VM", "error", err)
			}
			operation.Unlock()
		case <-ctx.Done():
			return
		default:
			// A command owns this user's VM; never interrupt it.
		}
	}
}

// The per-owner VM operation lock is held by the caller. Idle stops and new
// commands never renew the lifetime of the disk or its shared scratch data.
func (engine *Engine) expireShortChatVM(ctx context.Context, ownerID, scope string, days int) error {
	cutoff := time.Now().Add(-time.Duration(days) * shortChatDay)
	expired, err := engine.Store.ShortChatVMExpired(ownerID, cutoff)
	if err != nil || !expired {
		return err
	}

	var placement shortChatVMPlacement
	if err := engine.Store.Load(shortChatVMKind, ownerID, &placement); err != nil {
		return err
	}

	cleanup, cancel := context.WithTimeout(ctx, 60*time.Second)
	defer cancel()
	connection, machine, err := engine.dialShortChatVM(cleanup, placement.MemberID, ownerID)
	if err != nil {
		return err
	}
	defer connection.Close()
	if err := remote.RemoveShortChatVM(cleanup, connection, machine, scope); err != nil {
		return err
	}

	return engine.Store.Remove(shortChatVMKind, ownerID)
}

func (engine *Engine) stopIdleShortChatVM(ctx context.Context, ownerID, scope string) {
	var placement shortChatVMPlacement
	if engine.Store.Load(shortChatVMKind, ownerID, &placement) != nil || placement.Stopped {
		return
	}
	if placement.UsedAt.IsZero() {
		placement.UsedAt = time.Now().UTC()
		_ = engine.Store.Save(shortChatVMKind, ownerID, "", placement)
		return
	}
	if time.Since(placement.UsedAt) < shortChatVMIdleTime {
		return
	}

	stop, cancel := context.WithTimeout(ctx, 20*time.Second)
	defer cancel()
	connection, machine, err := engine.dialShortChatVM(stop, placement.MemberID, ownerID)
	if err != nil {
		return
	}
	defer connection.Close()
	if err := remote.StopShortChatVM(stop, connection, machine, scope); err == nil {
		placement.Stopped = true
		_ = engine.Store.Save(shortChatVMKind, ownerID, "", placement)
	}
}

func (engine *Engine) dialShortChatVM(ctx context.Context, memberID, account string) (*remote.Connection, domain.Machine, error) {
	if memberID == remote.LocalShortChatMachineID {
		return remote.LocalShortChatConnection(engine.installationID)
	}

	machine, err := engine.Remote.Connector.Machine(memberID)
	if err != nil {
		return nil, machine, err
	}
	owner, _, assigned := strings.Cut(account, "/")
	if !assigned {
		owner = ""
	}
	machine, err = remote.ChatMachineFor(machine, owner)
	if err != nil {
		return nil, machine, err
	}

	connection, err := engine.Remote.Connector.Dial(ctx, memberID)
	return connection, machine, err
}

func (engine *Engine) verifyShortChatVMOwner(chat domain.Agent) error {
	var stored domain.Agent
	if chat.ChatOwnerID == "" || chat.ProjectID != "" ||
		engine.Store.Load("agent", chat.ID, &stored) != nil ||
		stored.ChatOwnerID != chat.ChatOwnerID || stored.ExecutionTarget != chat.ExecutionTarget || stored.ProjectID != "" ||
		stored.Role != "main" || stored.ParentID != "" {
		return errors.New("short chat is unavailable")
	}
	return engine.activeChatOwner(stored)
}

// The default placement retains its existing ID. An explicit assignment
// gets an independent placement and workspace on each target.
func vmAccount(chat domain.Agent) string {
	if chat.ExecutionTarget == "" {
		return chat.ChatOwnerID
	}
	return chat.ChatOwnerID + "/" + shortChatDigest(chat.ChatOwnerID, chat.ExecutionTarget)
}

func (engine *Engine) shortChatWorkspace(chat domain.Agent) (string, string) {
	// The runner accepts at most 80 characters, including its project- prefix.
	scope := "shortchat-" + shortChatDigest(engine.installationID, vmAccount(chat))[:56]
	return scope, "chat-" + shortChatDigest(scope, chat.ID)
}

func (engine *Engine) loadShortChatPlacement(ownerID, machineID, poolID string) (shortChatVMPlacement, bool, error) {
	var placement shortChatVMPlacement
	err := engine.Store.Load(shortChatVMKind, ownerID, &placement)
	if errors.Is(err, sql.ErrNoRows) {
		return placement, false, nil
	}
	if err != nil {
		return placement, false, errors.New("could not load short-chat VM placement")
	}
	if placement.MemberID == "" || placement.TargetMachineID != machineID || placement.TargetPoolID != poolID {
		// Only the configured legacy target may supply files.
		return placement, false, errors.New("short-chat VM is pinned to a different target; explicit migration is required")
	}
	return placement, true, nil
}

func shortChatDigest(scope, value string) string {
	digest := sha256.Sum256([]byte(scope + "\x00" + value))
	return hex.EncodeToString(digest[:])
}
