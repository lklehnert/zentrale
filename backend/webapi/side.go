package webapi

import (
	"context"
	"net/http"
	"sync"
	"time"

	"github.com/gorilla/websocket"
	"github.com/lklehnert/zentrale/agent"
)

type sideQuestion struct {
	Type string `json:"type"`
	ID   string `json:"id"`
	Text string `json:"text"`
}

type sideAnswer struct {
	id   string
	text string
	err  error
}

// One authenticated socket owns one side conversation. Read/pong handling
// stays live during inference, so disconnect cancels work instead of waiting for
// the model's answer. No unload request or persisted cleanup ticket is required.
func (server *Server) side(w http.ResponseWriter, r *http.Request, agentID string) error {
	token := server.token(r)
	user, ok := server.Auth.User(token)
	if !ok {
		return reject(http.StatusUnauthorized)
	}

	if !server.sameOrigin(r) {
		return reject(http.StatusForbidden)
	}
	if err := server.projectAgentAccess(user, agentID, true); err != nil {
		return reject(http.StatusNotFound)
	}
	// Authentication probe without starting a session.
	if r.Method == http.MethodHead {
		w.WriteHeader(http.StatusNoContent)
		return nil
	}
	if !websocket.IsWebSocketUpgrade(r) {
		return reject(http.StatusUpgradeRequired, "a WebSocket upgrade is required")
	}

	ctx, cancel := context.WithTimeout(r.Context(), 30*time.Minute)
	defer cancel()
	if r.URL.Query().Get("thread") != "" {
		return reject(http.StatusBadRequest)
	}
	session, err := server.Engine.OpenSide(ctx, agentID)
	if err != nil {
		return reject(http.StatusBadRequest, err.Error())
	}
	defer session.Close()

	upgrader := websocket.Upgrader{CheckOrigin: server.sameOrigin, ReadBufferSize: 1024, WriteBufferSize: 4096}
	connection, err := upgrader.Upgrade(w, r, nil)
	if err != nil {
		return nil // The upgrader owns the HTTP error response.
	}
	defer connection.Close()
	changes, unsubscribe := server.Engine.Subscribe()
	defer unsubscribe()
	connection.SetReadLimit(20000)
	_ = connection.SetReadDeadline(time.Now().Add(35 * time.Second))
	connection.SetPongHandler(func(string) error {
		return connection.SetReadDeadline(time.Now().Add(35 * time.Second))
	})

	var writeMu sync.Mutex
	write := func(value any) bool {
		writeMu.Lock()
		defer writeMu.Unlock()
		if !server.Auth.Valid(token) {
			_ = connection.WriteControl(websocket.CloseMessage, websocket.FormatCloseMessage(sessionExpired, "authentication required"), time.Now().Add(time.Second))
			cancel()
			return false
		}

		_ = connection.SetWriteDeadline(time.Now().Add(5 * time.Second))
		if err := connection.WriteJSON(value); err != nil {
			cancel()
			return false
		}

		return true
	}

	questions := make(chan sideQuestion, 1)
	readerDone := make(chan struct{})
	go func() {
		defer close(readerDone)
		defer cancel()
		for {
			var question sideQuestion
			if err := connection.ReadJSON(&question); err != nil {
				return
			}

			select {
			case questions <- question:
			case <-ctx.Done():
				return
			}
		}
	}()

	var inference sync.WaitGroup
	defer func() {
		cancel()
		session.Cancel()
		_ = connection.Close()
		inference.Wait()
		<-readerDone
	}()

	answers := make(chan sideAnswer, 1)
	var activeID string
	var cancelAnswer context.CancelFunc
	seen := map[string]bool{}
	heartbeat := time.NewTicker(5 * time.Second)
	defer heartbeat.Stop()
	if !write(map[string]any{"type": "ready", "readOnly": true}) {
		return nil
	}

	for {
		select {
		case <-ctx.Done():
			return nil
		case <-session.Done():
			return nil
		case event, open := <-changes:
			if !open {
				return nil
			}
			if event.Type == "resources" {
				current, ok := server.Auth.User(token)
				if !ok || server.projectAgentAccess(current, agentID, true) != nil {
					return nil
				}
			}
		case <-heartbeat.C:
			if !server.Auth.Valid(token) {
				_ = connection.WriteControl(websocket.CloseMessage, websocket.FormatCloseMessage(sessionExpired, "authentication required"), time.Now().Add(time.Second))
				return nil
			}

			if err := connection.WriteControl(websocket.PingMessage, nil, time.Now().Add(time.Second)); err != nil {
				return nil
			}
		case question := <-questions:
			if current, ok := server.Auth.User(token); !ok || server.projectAgentAccess(current, agentID, true) != nil {
				return nil
			}
			if question.Type == "cancel" && cancelAnswer != nil && activeID == question.ID {
				cancelAnswer()
				continue
			}
			if question.Type != "question" || len(question.ID) == 0 || len(question.ID) > 64 || len(question.Text) > 16000 ||
				activeID != "" || seen[question.ID] {
				if !write(map[string]any{"type": "error", "id": question.ID, "error": "Question invalid, duplicated or another answer is still running."}) {
					return nil
				}
				continue
			}

			if len(seen) >= 64 {
				write(map[string]any{"type": "error", "error": "Socket question limit reached; reopen the side conversation."})
				return nil
			}

			seen[question.ID] = true
			activeID = question.ID
			answerContext, stopAnswer := context.WithCancel(ctx)
			cancelAnswer = stopAnswer
			inference.Add(1)
			go func(question sideQuestion, answerContext context.Context) {
				defer inference.Done()
				defer stopAnswer()
				text, err := session.AskContext(answerContext, question.Text, func(update agent.SideUpdate) {
					write(map[string]any{"type": update.Type, "id": question.ID, "text": update.Text})
				})
				select {
				case answers <- sideAnswer{id: question.ID, text: text, err: err}:
				case <-ctx.Done():
				}
			}(question, answerContext)
		case answer := <-answers:
			cancelAnswer()
			activeID, cancelAnswer = "", nil
			message := map[string]any{"type": "done", "id": answer.id, "text": answer.text}
			if answer.err != nil {
				message = map[string]any{"type": "error", "id": answer.id, "error": answer.err.Error()}
			}

			if !write(message) {
				return nil
			}
		}
	}
}
