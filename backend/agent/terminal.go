package agent

import (
	"context"
	"log/slog"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/remote"
)

// Terminal shares VS Code's preparation without starting VS Code. Activity
// and leases remain held until use returns and the PTY is closed.
func (engine *Engine) Terminal(ctx context.Context, projectID, agentID string, cols, rows int, use func(context.Context, *remote.Terminal) error) error {
	_, err := engine.withEditorEnvironment(ctx, projectID, agentID, func(ctx context.Context, connection *remote.Connection, machine domain.Machine, project domain.Project, target remote.EditorTarget) (domain.EditorSession, error) {
		logStartup := func(lockWait, ptyStart time.Duration, ready bool) {
			// Exactly one startup receipt, before use() can keep the terminal
			// open for hours. No commands, input, credentials or error text.
			slog.Info("terminal startup", "project", project.ID, "agent", target.AgentID, "machine", machine.ID,
				"lock_wait_ms", lockWait.Milliseconds(), "pty_start_ms", ptyStart.Milliseconds(), "ready", ready, "error", !ready)
		}
		remote.ReportStartupPhase(ctx, "waiting_runtime")
		lockStarted := time.Now()
		if err := target.RuntimeLock.Lock(ctx); err != nil {
			logStartup(time.Since(lockStarted), 0, false)
			return domain.EditorSession{}, err
		}
		lockWait := time.Since(lockStarted)
		ptyStarted := time.Now()
		terminal, err := remote.StartTerminal(ctx, connection, machine, project, target, cols, rows)
		ptyStart := time.Since(ptyStarted)
		target.RuntimeLock.Unlock()
		logStartup(lockWait, ptyStart, err == nil)
		if err != nil {
			return domain.EditorSession{}, err
		}
		defer terminal.Close()
		return domain.EditorSession{}, use(ctx, terminal)
	})
	return err
}

// Selection and VPN policy stay fixed throughout a terminal or file transfer.
type WorkspaceTarget struct {
	owner, id, selection, target string
	vpn                          bool
}

func (engine *Engine) ChatWorkspaceTarget(owner, id string) (WorkspaceTarget, error) {
	chat, err := engine.Store.OwnedChat(owner, id)
	if err != nil || chat.ChatOwnerID != owner || chat.ProjectID != "" || chat.Role != "main" || engine.agentRemoving(id) || engine.activeChatOwner(chat) != nil {
		return WorkspaceTarget{}, errConversationUnavailable
	}
	settings, err := engine.chatExecution(chat)
	if err != nil || !settings.enabled() {
		return WorkspaceTarget{}, errConversationUnavailable
	}
	return WorkspaceTarget{owner, id, chat.ExecutionTarget, settings.VMTarget, chat.RequireVPN}, nil
}

func (engine *Engine) withChatWorkspace(target WorkspaceTarget, use func(domain.Agent) error) error {
	release := engine.useEnvironment(target.id)
	defer release()
	if current, err := engine.ChatWorkspaceTarget(target.owner, target.id); err != nil || current != target {
		return errConversationUnavailable
	}
	if target.vpn {
		done, err := engine.protect()
		if err != nil {
			return err
		}
		defer done()
	}
	chat := domain.Agent{ID: target.id, ChatOwnerID: target.owner, ExecutionTarget: target.selection, RequireVPN: target.vpn}
	return use(chat)
}

func (engine *Engine) ChatTerminal(request context.Context, target WorkspaceTarget, cols, rows int, use func(context.Context, *remote.Terminal) error) error {
	return engine.withChatWorkspace(target, func(chat domain.Agent) error {
		ctx, cancel := context.WithCancel(request)
		defer cancel()
		stop := context.AfterFunc(engine.ctx, cancel)
		defer stop()

		// Keep the connection, pool slot and VM alive, but release the account's
		// startup lock as soon as the relay has acknowledged the geometry.
		hold := "terminal-" + NewID()
		var terminal *remote.Terminal
		var operation *vmOperation
		err := engine.withConversationVM(ctx, chat, nil, func(boot context.Context, connection *remote.Connection, machine domain.Machine, scope, directory string) error {
			if current, err := engine.ChatWorkspaceTarget(target.owner, target.id); err != nil || current != target {
				return errConversationUnavailable
			}
			timeout := context.AfterFunc(boot, cancel)
			var err error
			terminal, err = remote.StartChatTerminal(ctx, connection, machine, scope, directory, cols, rows)
			if !timeout() {
				cancel()
				if terminal != nil {
					terminal.Close()
				}
				return boot.Err()
			}
			if err != nil {
				return err
			}
			operation = engine.shortChatOperation(scope)
			operation.terminals.Add(1)
			engine.Remote.Hold(scope, hold)
			return nil
		})
		if err != nil {
			return err
		}
		defer engine.Remote.Release("job:" + hold)
		defer operation.terminals.Add(-1)
		defer terminal.Close()
		return use(ctx, terminal)
	})
}
