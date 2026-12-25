package webapi

import (
	"context"
	"encoding/json"
	"errors"
	"net"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"

	"github.com/gorilla/websocket"
	"github.com/graphql-go/graphql"
	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/auth"
	"github.com/lklehnert/zentrale/auth/oidc"
	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/vpn"
	"github.com/lklehnert/zentrale/vscode"
	"golang.org/x/crypto/ssh"
)

type Server struct {
	VPN    *vpn.Controller
	Store  *datastore.Instance
	Auth   *auth.Service
	OIDC   *oidc.Client
	Engine *agent.Engine

	Frontend     string
	Origin       string
	SecureCookie bool
	Workbench    *vscode.Workbench
}

func hostPublic(raw []byte) string {
	key, err := ssh.ParsePublicKey(raw)
	if err != nil {
		return ""
	}

	return strings.TrimSpace(string(ssh.MarshalAuthorizedKey(key)))
}

func (server *Server) sameOrigin(r *http.Request) bool {
	origin := r.Header.Get("Origin")
	if origin == "" {
		return true
	}

	u, err := url.Parse(origin)
	if err != nil {
		return false
	}

	if server.Origin != "" {
		return origin == server.Origin
	}

	return (u.Scheme == "https" || u.Scheme == "http") && u.Host == r.Host
}

func (server *Server) token(r *http.Request) string {
	cookie, err := r.Cookie("zentrale_session")
	if err != nil {
		return ""
	}

	return cookie.Value
}

func (server *Server) Handler() (http.Handler, error) {
	if server.Workbench == nil {
		server.Workbench = vscode.NewWorkbench("")
	}

	schema, err := server.Schema()
	if err != nil {
		return nil, err
	}

	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if err := server.dispatch(w, r, schema); err != nil {
			failure, ok := err.(httpFailure)
			if !ok {
				failure = httpFailure{http.StatusInternalServerError, http.StatusText(http.StatusInternalServerError)}
			}
			_ = writeJSON(w, failure.code, map[string]string{"message": failure.message})
		}
	}), nil
}

func (server *Server) graph(w http.ResponseWriter, r *http.Request, schema graphql.Schema) error {
	if !server.sameOrigin(r) {
		return reject(403, "origin rejected")
	}

	if !strings.HasPrefix(r.Header.Get("Content-Type"), "application/json") {
		return reject(415, "application/json required")
	}

	var request struct {
		Query         string         `json:"query"`
		Variables     map[string]any `json:"variables"`
		OperationName string         `json:"operationName"`
	}
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 128*1024)).Decode(&request); err != nil {
		return reject(400, "invalid GraphQL request")
	}

	user, receipt := server.Auth.Session(server.token(r))
	valid := receipt != ""
	// A tab can outlive its login cookie. A replay must still belong to the
	// same account, even if both users may write to this conversation.
	if expected := r.Header.Get("X-Zentrale-Account"); valid && expected != "" && expected != user.ID {
		return reject(http.StatusConflict, "account changed")
	}
	if err := ValidateQuery(request.Query, request.OperationName, valid); err != nil {
		status := http.StatusBadRequest
		if errors.Is(err, errAuthenticationRequired) {
			status = http.StatusUnauthorized
		}
		return writeJSON(w, status, graphQLErrorResult(err))
	}

	secure := server.SecureCookie || r.TLS != nil

	origin := server.Origin
	if origin == "" {
		scheme := "http"
		if secure {
			scheme = "https"
		}

		origin = scheme + "://" + r.Host
	}

	session := &requestState{
		authenticated: valid,
		user:          user,
		sessionHash:   receipt,
		origin:        origin,
		client:        clientAddress(r),
	}
	session.login = func(username, password string) (bool, error) {
		token, err := server.Auth.LoginAccount(username, password, session.client)
		if err != nil {
			return false, err
		}

		server.setSessionCookie(w, r, token)
		session.user, session.sessionHash = server.Auth.Session(token)
		session.authenticated = session.sessionHash != ""

		return session.authenticated, nil
	}

	session.logout = func() error {
		err := server.Store.DeleteUserSession(session.sessionHash)
		server.setSessionCookie(w, r, "")
		session.authenticated = false
		session.user = domain.User{}
		session.sessionHash = ""

		return err
	}

	ctx := context.WithValue(r.Context(), requestKey{}, session)
	result := graphql.Do(graphql.Params{
		Schema:         schema,
		RequestString:  request.Query,
		VariableValues: request.Variables,
		OperationName:  request.OperationName,
		Context:        ctx,
	})
	if (valid || session.authenticated) && isMutationOperation(request.Query, request.OperationName) {
		// Cover key/configuration resolvers that do not otherwise emit engine
		// events. Never include query/variables: they can contain credentials.
		// Partial mutation errors may still follow committed earlier fields.
		server.Engine.Emit("resource_changed", "", nil)
	}

	return writeJSON(w, 200, result)
}

func (server *Server) events(w http.ResponseWriter, r *http.Request, schema graphql.Schema) error {
	token := server.token(r)
	if !server.Auth.Valid(token) {
		return reject(http.StatusUnauthorized)
	}

	if !server.sameOrigin(r) {
		return reject(http.StatusForbidden)
	}

	upgrader := websocket.Upgrader{
		CheckOrigin:     server.sameOrigin,
		ReadBufferSize:  1024,
		WriteBufferSize: 4096,
	}

	conn, err := upgrader.Upgrade(w, r, nil)
	if err != nil {
		return nil // The upgrader owns the HTTP error response.
	}
	defer conn.Close()
	defer func() {
		if !server.Auth.Valid(token) {
			_ = conn.WriteControl(websocket.CloseMessage,
				websocket.FormatCloseMessage(sessionExpired, errAuthenticationRequired.Error()),
				time.Now().Add(10*time.Second))
		}
	}()

	ctx, cancel := context.WithCancel(r.Context())
	defer cancel()
	client := clientAddress(r)
	conn.SetReadLimit(socketQueryReadLimit)
	_ = conn.SetReadDeadline(time.Now().Add(70 * time.Second))
	conn.SetPongHandler(func(string) error {
		return conn.SetReadDeadline(time.Now().Add(70 * time.Second))
	})
	commands := make(chan socketQueryRequest, socketQueryLimit)
	pongs := make(chan string, 4)
	conn.SetPingHandler(func(data string) error {
		select {
		case pongs <- data:
			return nil
		default:
			return errors.New("event control queue full")
		}
	})
	conn.SetCloseHandler(func(code int, text string) error { return &websocket.CloseError{Code: code, Text: text} })
	go func() {
		defer cancel()
		for {
			kind, data, err := conn.ReadMessage()
			if err != nil || kind != websocket.TextMessage {
				return
			}
			var command socketQueryRequest
			if err := json.Unmarshal(data, &command); err != nil {
				return
			}
			select {
			case commands <- command:
			case <-ctx.Done():
				return
			default:
				return // Bounded input queue: a flooding client is closed.
			}
		}
	}()
	events, unsubscribe := server.Engine.Subscribe()
	defer unsubscribe()

	after, _ := strconv.ParseInt(r.URL.Query().Get("after"), 10, 64)
	if r.URL.Query().Get("after") == "latest" {
		// A fresh page reads current state through GraphQL, not the entire
		// durable event history. Subscribe first so concurrent changes remain
		// queued, and send a watermark to close the query/subscribe race.
		after, err = server.Store.LatestEventID()
		if err != nil {
			return nil
		}
		if ctx.Err() != nil || !server.Auth.Valid(token) {
			return nil
		}
		_ = conn.SetWriteDeadline(time.Now().Add(10 * time.Second))
		if err := conn.WriteJSON(domain.Event{ID: after, Type: "sync"}); err != nil {
			return nil
		}
	}
	send := func(event domain.Event) error {
		user, authenticated := server.Auth.User(token)
		if ctx.Err() != nil || !authenticated {
			return errors.New("event session expired")
		}
		if event.ID != 0 && event.ID <= after {
			return nil
		}
		if event.ID != 0 {
			after = event.ID
		}
		if event.AgentID != "" && server.agentAccess(user, event.AgentID, false) != nil {
			return nil
		}
		if event.AgentID == "" {
			switch event.Type {
			case "resource_changed", "resources", "editor", "environment_reset", "provider", "provider_login", "model", "response_reset":
				// These are invalidations, not authorization to read a resource.
				event.Data = ""
			default:
				if !user.IsAdmin() {
					return nil
				}
			}
		}

		_ = conn.SetWriteDeadline(time.Now().Add(10 * time.Second))

		if err := conn.WriteJSON(event); err != nil {
			return err
		}

		return nil
	}

	for {
		past, err := server.Store.Events(after, 500)
		if err != nil {
			return nil
		}

		for _, event := range past {
			if err := send(event); err != nil {
				return nil
			}
		}

		if len(past) < 500 {
			break
		}
	}

	ticker := time.NewTicker(25 * time.Second)
	defer ticker.Stop()
	queries := newSocketQueries()
	results := make(chan socketQueryResult, socketQueryConcurrency)
	executions := map[uint64]*socketQueryExecution{}
	works := map[uint64]socketQueryWork{}
	timeout := time.NewTimer(time.Hour)
	defer timeout.Stop()
	defer func() {
		for _, execution := range executions {
			execution.stop()
		}
	}()
	writeSnapshot := func(response socketQueryResponse) error {
		if ctx.Err() != nil || !server.Auth.Valid(token) {
			return errors.New("event session expired")
		}
		_ = conn.SetWriteDeadline(time.Now().Add(10 * time.Second))
		return conn.WriteJSON(response)
	}

	for {
		for work := queries.schedule(); work != nil; work = queries.schedule() {
			if !server.Auth.Valid(token) {
				return nil
			}
			execution := startSocketQueryExecution(ctx)
			executions[work.generation] = execution
			works[work.generation] = *work
			task := socketQueryTask{ctx: execution.ctx, work: *work, results: results,
				execute: func(ctx context.Context, request socketQueryRequest) any {
					return server.executeSocketQuery(ctx, schema, token, client, request)
				}}
			if !eventSocketQueryPool().submit(task) {
				execution.stop()
				delete(executions, work.generation)
				delete(works, work.generation)
				queries.fail(*work)
				if err := writeSnapshot(socketQueryError(work.request.RequestID, "snapshot executor saturated; resubscribe to retry")); err != nil {
					return nil
				}
			}
		}
		if !timeout.Stop() {
			select {
			case <-timeout.C:
			default:
			}
		}
		wait := time.Hour
		for _, execution := range executions {
			deadline, _ := execution.ctx.Deadline()
			wait = min(wait, max(time.Nanosecond, time.Until(deadline)))
		}
		timeout.Reset(wait)
		select {
		case <-ctx.Done():
			return nil
		case <-timeout.C:
			for generation, execution := range executions {
				if execution.ctx.Err() == nil {
					continue
				}
				work := works[generation]
				execution.stop()
				delete(executions, generation)
				delete(works, generation)
				queries.fail(work)
				if err := writeSnapshot(socketQueryError(work.request.RequestID, "snapshot timed out; resubscribe to retry")); err != nil {
					return nil
				}
			}
		case command := <-commands:
			if !server.Auth.Valid(token) || len(command.RequestID) == 0 || len(command.RequestID) > 128 {
				return nil
			}
			if command.Type == "unsubscribe" {
				if subscription := queries.subscriptions[command.RequestID]; subscription != nil {
					generation := subscription.generation
					executions[generation].stop()
					delete(executions, generation)
					delete(works, generation)
				}
			}
			if failure := queries.command(command); failure != nil {
				if err := writeSnapshot(*failure); err != nil {
					return nil
				}
			}
		case result := <-results:
			execution := executions[result.work.generation]
			if execution == nil {
				continue
			}
			expired := execution.ctx.Err() != nil
			execution.stop()
			delete(executions, result.work.generation)
			delete(works, result.work.generation)
			if expired {
				queries.fail(result.work)
				if err := writeSnapshot(socketQueryError(result.work.request.RequestID, "snapshot timed out; resubscribe to retry")); err != nil {
					return nil
				}
				continue
			}
			if response := queries.receive(result); response != nil {
				if err := writeSnapshot(*response); err != nil {
					return nil
				}
			}
		case data := <-pongs:
			if err := conn.WriteControl(websocket.PongMessage, []byte(data), time.Now().Add(10*time.Second)); err != nil {
				return nil
			}
		case event, ok := <-events:
			if !ok {
				return nil
			}

			if err := send(event); err != nil {
				return nil
			}
			if event.ID != 0 {
				queries.invalidate()
			}
		case <-ticker.C:
			if !server.Auth.Valid(token) {
				return nil
			}

			if err := conn.WriteControl(websocket.PingMessage, nil, time.Now().Add(10*time.Second)); err != nil {
				return nil
			}
		case <-r.Context().Done():
			return nil
		}
	}
}

// Use the actual peer for login throttling. Forwarded headers are untrusted
// unless a deployment explicitly implements a trusted reverse-proxy boundary.
func clientAddress(request *http.Request) string {
	address, _, err := net.SplitHostPort(request.RemoteAddr)
	if err != nil {
		return request.RemoteAddr
	}

	return address
}
