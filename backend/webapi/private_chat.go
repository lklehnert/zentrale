package webapi

import (
	"context"
	"errors"
	"net/http"
	"time"

	"github.com/gorilla/websocket"
	"github.com/labstack/echo/v4"
	"github.com/lklehnert/zentrale/agent"
)

const privateChatIdle = 30 * time.Minute

type privateRequest struct {
	Compatible bool               `json:"compatible,omitempty"`
	Remove     bool               `json:"remove,omitempty"`
	Writable   bool               `json:"writable,omitempty"`
	ID         string             `json:"id,omitempty"`
	Type       string             `json:"type"`
	Text       string             `json:"text"`
	File       *agent.PrivateFile `json:"file,omitempty"`
}

// A socket never appears in the persistent event stream. Authentication and
// idle time are independent of transport pings and inference progress.
func (server *Server) privateChat(request echo.Context) error {
	token := server.token(request.Request())
	user, ok := server.Auth.User(token)
	if !ok {
		return echo.ErrUnauthorized
	}
	if !server.sameOrigin(request.Request()) {
		return echo.ErrForbidden
	}
	if !websocket.IsWebSocketUpgrade(request.Request()) {
		return echo.NewHTTPError(http.StatusUpgradeRequired)
	}
	upgrader := websocket.Upgrader{CheckOrigin: server.sameOrigin}
	conn, err := upgrader.Upgrade(request.Response(), request.Request(), http.Header{"Cache-Control": {"no-store"}})
	if err != nil {
		return err
	}
	defer conn.Close()
	ctx, cancel := context.WithCancel(request.Request().Context())
	defer cancel()
	chat, err := server.Engine.OpenPrivateChat(ctx, user.ID)
	if err != nil {
		reason := "unavailable"
		if errors.Is(err, agent.ErrVPNRequired) {
			reason = "vpn"
		}
		if errors.Is(err, agent.ErrPrivateModelMissing) {
			reason = "unconfigured"
		}
		_ = conn.WriteControl(websocket.CloseMessage, websocket.FormatCloseMessage(4003, reason), time.Now().Add(time.Second))
		return nil
	}
	defer chat.Close()
	servePrivateChat(ctx, conn, chat, func() bool { return server.Auth.Valid(token) }, privateChatIdle)
	return nil
}

func servePrivateChat(parent context.Context, conn *websocket.Conn, chat *agent.PrivateChat, valid func() bool, timeout time.Duration) {
	ctx, cancel := context.WithCancel(parent)
	defer cancel()
	defer conn.Close()
	conn.SetReadLimit(36 << 20)
	_ = conn.SetReadDeadline(time.Now().Add(45 * time.Second))
	conn.SetPongHandler(func(string) error { return conn.SetReadDeadline(time.Now().Add(45 * time.Second)) })
	requests := make(chan privateRequest)
	go func() {
		defer cancel()
		for {
			var req privateRequest
			if conn.ReadJSON(&req) != nil {
				return
			}
			select {
			case requests <- req:
			case <-ctx.Done():
				return
			}
		}
	}()
	send := func(value any) bool {
		_ = conn.SetWriteDeadline(time.Now().Add(5 * time.Second))
		return valid() && conn.WriteJSON(value) == nil
	}
	if !send(map[string]any{"type": "ready", "model": chat.Settings().Model.ModelID, "providerKind": chat.ProviderKind, "effort": chat.Settings().Model.ReasoningLevel, "levels": chat.Levels, "search": chat.Settings().SearchProvider, "vm": chat.VMEnabled}) {
		return
	}
	idle := time.NewTimer(timeout)
	defer idle.Stop()
	deadline := time.Now().Add(timeout)
	heartbeat := time.NewTicker(10 * time.Second)
	defer heartbeat.Stop()
	updates := make(chan agent.PrivateUpdate)
	inbox := agent.NewPrivateInbox()
	var stop context.CancelFunc
	stopping := false
	start := func() {
		turnCtx, end := context.WithCancel(ctx)
		stop = end
		go func(in *agent.PrivateInbox) {
			defer end()
			emit := func(update agent.PrivateUpdate) {
				select {
				case updates <- update:
				case <-ctx.Done():
				}
			}
			answer, err := chat.Ask(turnCtx, in, emit)
			if err != nil {
				emit(agent.PrivateUpdate{Type: "error"})
				return
			}
			emit(agent.PrivateUpdate{Type: "done", Text: answer})
		}(inbox)
	}
	defer func() {
		if stop != nil {
			stop()
		}
	}()
	for {
		select {
		case <-idle.C:
			return
		case <-ctx.Done():
			return
		case <-chat.Done():
			return
		case <-heartbeat.C:
			if !valid() || conn.WriteControl(websocket.PingMessage, nil, time.Now().Add(time.Second)) != nil {
				return
			}
		case req := <-requests:
			if !valid() || !time.Now().Before(deadline) {
				return
			}
			switch req.Type {
			case "activity":
			case "ssh":
				if stop != nil {
					continue
				}
				access, err := chat.SSHAccess(req.Compatible)
				if !send(map[string]any{"type": "ssh", "key": access.PublicKey, "compatiblePublicKey": access.CompatiblePublicKey, "accepted": err == nil}) {
					return
				}
			case "repository":
				if stop != nil {
					continue
				}
				sources, err := chat.EditRepository(req.Text, req.Remove, req.Writable)
				if !send(map[string]any{"type": "repository", "accepted": err == nil, "sources": sources}) {
					return
				}
			case "thinking":
				ok := stop == nil && chat.SetEffort(req.Text)
				if !send(map[string]any{"type": "thinking", "accepted": ok, "effort": req.Text}) {
					return
				}
			case "cancel":
				if stop == nil {
					continue
				}
				stopping = true
				stop()
			case "question", "steer":
				if stopping || !inbox.Submit(req.ID, req.Text, req.File) {
					if !send(agent.PrivateUpdate{Type: "rejected", ID: req.ID, More: stop != nil}) {
						return
					}
					continue
				}
				if stop == nil {
					start()
				}
			default:
				return
			}
			deadline = time.Now().Add(timeout)
			idle.Reset(timeout)
		case update := <-updates:
			if !time.Now().Before(deadline) {
				return
			}
			terminal := update.Type == "done" || update.Type == "error"
			if terminal {
				stop()
				stop = nil
				if stopping || update.Type == "error" {
					inbox = agent.NewPrivateInbox()
				}
				stopping = false
				update.More = inbox.Pending()
			}
			if !send(update) {
				return
			}
			if terminal && update.More {
				start()
			}
		}
	}
}
