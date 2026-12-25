package agent

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"strings"
	"sync"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

// SideSession owns a separate, temporary Codex thread for one socket.
type SideSession struct {
	engine   *Engine
	root     domain.Agent
	focusID  string
	ctx      context.Context
	cancel   context.CancelFunc
	stop     func() bool
	once     sync.Once
	mu       sync.Mutex
	client   *codexproxy.Client
	closeVM  func()
	cwd      string
	threadID string
	config   inferenceConfig
}

func (engine *Engine) OpenSide(ctx context.Context, agentID string) (*SideSession, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if engine.agentRemoving(agentID) {
		return nil, errAgentRemoving
	}
	var record domain.Agent
	if err := engine.Store.Load("agent", agentID, &record); err != nil {
		return nil, err
	}
	if record.ProjectID == "" {
		if record.ParentID != "" || record.Role != "main" || engine.activeChatOwner(record) != nil {
			return nil, errConversationUnavailable
		}
	} else if record.ChatOwnerID != "" {
		return nil, errConversationUnavailable
	}
	if err := engine.ctx.Err(); err != nil {
		return nil, err
	}
	root, err := engine.publicThreadRoot(record)
	if err != nil {
		return nil, err
	}
	select {
	case engine.sideSlots <- struct{}{}:
	default:
		return nil, errors.New("too many open side conversations")
	}

	sessionCtx, cancel := context.WithCancel(ctx)
	session := &SideSession{engine: engine, root: root, focusID: record.ID, ctx: sessionCtx, cancel: cancel}
	engine.workers.Add(1)
	session.stop = context.AfterFunc(engine.ctx, cancel)
	context.AfterFunc(sessionCtx, session.Close)
	return session, nil
}

func (session *SideSession) Cancel() { session.cancel() }

func (session *SideSession) Done() <-chan struct{} { return session.ctx.Done() }

func (session *SideSession) Close() {
	session.once.Do(func() {
		session.cancel()
		session.stop()
		session.mu.Lock()
		session.closeClient()
		session.mu.Unlock()
		<-session.engine.sideSlots
		session.engine.workers.Done()
	})
}

func (session *SideSession) closeClient() {
	if session.client != nil {
		session.client.Close()
		session.client = nil
	}
	if session.closeVM != nil {
		session.closeVM()
		session.closeVM = nil
	}
}

func (session *SideSession) start(ctx context.Context, focus domain.Agent) error {
	engine := session.engine
	config, err := engine.inferenceConfiguration(ctx, session.root)
	if err != nil {
		return err
	}
	thread, err := engine.Store.CodexThread(session.focusID)
	var history json.RawMessage
	var historyDirectory string
	switch {
	// Only a compatible project executor can service tools inherited
	// from a native fork. Otherwise seed the bounded visible transcript.
	case err == nil && focus.ProjectID != "" && thread.ProviderID == config.Provider.ID:
		historyDirectory = engine.Store.CodexChatDirectory(session.focusID)
	case err == nil || errors.Is(err, sql.ErrNoRows):
		thread.ThreadID = ""
		history, err = engine.Store.CodexChatHistory(ctx, session.focusID, "")
		if err != nil {
			return err
		}
	default:
		return err
	}
	workspace, err := engine.sideWorkspace(ctx, session.ctx, focus)
	if err != nil {
		session.closeClient()
		return err
	}
	cwd := workspace.cwd
	session.cwd, session.closeVM = cwd, workspace.close
	client, err := codexproxy.StartSession(session.ctx, codexproxy.Session{
		HistoryDirectory: historyDirectory, Provider: config.Provider, Model: config.Model,
		CacheKey: "side:" + session.focusID, Side: true, Relay: workspace.relay,
	})
	if err != nil {
		session.closeClient()
		return err
	}
	session.client = client
	session.config = config
	session.threadID, err = codexproxy.OpenSide(ctx, client, thread.ThreadID, cwd, history, max(1024, config.Model.ContextWindow/3))
	if err != nil {
		session.closeClient()
	}
	return err
}

type SideUpdate struct {
	Type string `json:"type"`
	Text string `json:"text,omitempty"`
}

func (session *SideSession) Ask(question string, emit func(SideUpdate)) (string, error) {
	return session.AskContext(session.ctx, question, emit)
}

func (session *SideSession) AskContext(caller context.Context, question string, emit func(SideUpdate)) (string, error) {
	if strings.TrimSpace(question) == "" || len(question) > 16000 {
		return "", errors.New("side question must contain 1–16000 bytes")
	}
	session.mu.Lock()
	defer session.mu.Unlock()
	ctx, cancel := context.WithTimeout(session.ctx, 2*time.Minute)
	defer cancel()
	stop := context.AfterFunc(caller, cancel)
	defer stop()
	if err := caller.Err(); err != nil {
		return "", err
	}
	if err := ctx.Err(); err != nil {
		return "", err
	}
	// Prevent placement, VPN changes or removal during a question, while
	// allowing the main turn to continue. An idle drawer holds no lease.
	release := session.engine.useEnvironment(session.focusID)
	defer release()
	focus, err := session.engine.threadMember(session.root, session.focusID)
	if err != nil {
		return "", err
	}
	root := focus
	if focus.ID != session.root.ID {
		root, err = session.engine.threadMember(session.root, session.root.ID)
		if err != nil {
			return "", err
		}
	}
	if root.ChatOwnerID != session.root.ChatOwnerID || session.engine.agentRemoving(root.ID) || (root.ProjectID == "" && session.engine.activeChatOwner(root) != nil) {
		return "", errConversationUnavailable
	}
	if root.RequireVPN {
		done, err := session.engine.protect()
		if err != nil {
			return "", err
		}
		defer done()
	}
	session.root = root
	account, err := session.engine.usageAccount(root)
	if err != nil {
		return "", err
	}
	if account.MonthlyTokenLimit > 0 || account.MonthlyCostLimit > 0 {
		return "", errOpaqueUsage
	}
	if session.client != nil {
		choice, err := session.engine.recordModelChoice(root)
		if err != nil {
			return "", err
		}
		if choice.ProviderID != session.config.Provider.ID || choice.ModelID != session.config.Model.ID {
			return "", errors.New("model changed, reopen the side conversation")
		}
	} else {
		if err := session.start(ctx, focus); err != nil {
			return "", err
		}
	}

	var answer string
	var streamed int
	client := session.client
	params := map[string]any{"input": []map[string]string{{"type": "text", "text": question}}}
	if session.cwd != "" {
		params["cwd"] = session.cwd
		params["environments"] = codexproxy.VMEnvironments(session.cwd)
		// The guest executor has already applied read-only mounts with guest networking.
		params["sandboxPolicy"] = map[string]string{"type": "externalSandbox", "networkAccess": "enabled"}
	}
	reusable, err := client.InterruptibleTurn(ctx, session.ctx, session.threadID, params, func(ctx context.Context, message codexproxy.Message) error {
		if len(message.Params) == 0 {
			return client.Reject(message)
		}
		var event struct {
			ThreadID, Delta string
			Item            struct{ Type, Text string }
			TokenUsage      struct {
				Last struct{ InputTokens, OutputTokens, CachedInputTokens int }
			}
		}
		if err := json.Unmarshal(message.Params, &event); err != nil {
			return err
		}
		if event.ThreadID != session.threadID {
			return client.Reject(message)
		}
		switch message.Method {
		case "item/agentMessage/delta":
			streamed += len(event.Delta)
			if streamed > 48000 {
				return errors.New("side answer exceeded its output limit")
			}
			if emit != nil && caller.Err() == nil {
				emit(SideUpdate{Type: "delta", Text: event.Delta})
			}
		case "item/tool/call":
			// A native fork can advertise the parent's dynamic tool definitions.
			// Zentrale does not forward these calls from a read-only side thread.
			if len(message.ID) != 0 {
				return client.Reply(message.ID, map[string]any{
					"success": false, "contentItems": []map[string]string{
						{"type": "inputText", "text": "This tool is unavailable in side conversations."},
					},
				})
			}
		case "item/completed":
			if event.Item.Type == "agentMessage" {
				answer = event.Item.Text
			}
		case "thread/tokenUsage/updated":
			usage := event.TokenUsage.Last
			return session.engine.recordCodexUsage(session.root, session.config, providers.Result{
				InputTokens: usage.InputTokens, OutputTokens: usage.OutputTokens, CachedTokens: usage.CachedInputTokens,
				UsageKnown: true, CacheReadKnown: true,
			})
		default:
			return client.Reject(message)
		}
		return nil
	})
	if !reusable {
		session.closeClient()
	}
	if err != nil {
		return "", err
	}
	if len(answer) == 0 || len(answer) > 48000 {
		return "", errors.New("Codex did not return a bounded side answer")
	}
	return answer, nil
}
