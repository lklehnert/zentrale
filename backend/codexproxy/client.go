package codexproxy

import (
	"bufio"
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"strings"
	"syscall"
	"time"
)

//go:embed version
var version string

func Version() string { return strings.TrimSpace(version) }

var ErrAppServerClosed = fmt.Errorf("Codex App Server stream ended: %w", io.ErrUnexpectedEOF)

type Message struct {
	ID     json.RawMessage `json:"id,omitempty"`
	Method string          `json:"method,omitempty"`
	Params json.RawMessage `json:"params,omitempty"`
	Result json.RawMessage `json:"result,omitempty"`
	Error  *RPCError       `json:"error,omitempty"`
}

type RPCError struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

func (failure *RPCError) Error() string {
	return fmt.Sprintf("Codex RPC %d: %s", failure.Code, failure.Message)
}

type readResult struct {
	message Message
	err     error
}

// TurnSteering wakes the chat worker when it has a new instruction for the
// active native turn. Deliver runs on the same worker as the RPC event handler.
type TurnSteering struct {
	// Session lives until the user stops the worker. Its workspace can die
	// independently while the App Server is delivering a completed turn.
	Session context.Context
	Wake    <-chan struct{}
	Deliver func(ctx context.Context, turnID string) error
	// AfterStart runs once the explicit turn has been admitted. Activating
	// goals before that point can race turn/start with an automatic turn.
	AfterStart func(context.Context) error
}

// Client is owned by one chat worker. That worker can answer server requests
// from its event handler while waiting for an RPC reply or turn to complete.
type Client struct {
	connection    *net.UnixConn
	cancel        context.CancelFunc
	closeEndpoint func()

	input    *json.Encoder
	receive  chan readResult
	nextID   uint64
	Handle   func(context.Context, Message) error
	Steering *TurnSteering
}

func start(ctx context.Context, spec launch) (*Client, error) {
	conn, err := dialWorker(ctx)
	if err != nil {
		return nil, err
	}
	lifetime, cancel := context.WithCancel(ctx)
	context.AfterFunc(lifetime, func() { _ = conn.Close() })
	input := json.NewEncoder(conn)
	if err := input.Encode(spec); err != nil {
		cancel()
		return nil, fmt.Errorf("launch isolated Codex session: %w", err)
	}
	client := &Client{connection: conn, cancel: cancel, input: input, receive: make(chan readResult)}
	go client.read(lifetime, conn)
	initialize := map[string]any{
		"clientInfo":   map[string]string{"name": "zentrale", "version": "1"},
		"capabilities": map[string]bool{"experimentalApi": true},
	}
	if err := client.Call(ctx, "initialize", initialize, nil); err != nil {
		client.Close()
		return nil, err
	}
	if err := client.send(Message{Method: "initialized"}); err != nil {
		client.Close()
		return nil, err
	}
	return client, nil
}

func (client *Client) Close() {
	if client.closeEndpoint != nil {
		defer client.closeEndpoint()
	}
	_ = client.connection.CloseWrite()
	stop := time.AfterFunc(5*time.Second, client.cancel)
	for range client.receive {
	}
	stop.Stop()
	client.cancel()
	_ = client.connection.Close()
}

func (client *Client) read(ctx context.Context, stdout io.Reader) {
	defer close(client.receive)
	reader := bufio.NewScanner(stdout)
	reader.Buffer(make([]byte, 64*1024), 32*1024*1024)
	deliver := func(result readResult) bool {
		select {
		case <-ctx.Done():
			return false
		case client.receive <- result:
			return true
		}
	}
	for reader.Scan() {
		var event Message
		err := json.Unmarshal(reader.Bytes(), &event)
		if !deliver(readResult{message: event, err: err}) || err != nil {
			return
		}
	}
	if err := reader.Err(); err != nil {
		if errors.Is(err, os.ErrClosed) || errors.Is(err, syscall.ECONNRESET) {
			err = ErrAppServerClosed
		}
		deliver(readResult{err: err})
	}
}

func (client *Client) Next(ctx context.Context) (Message, error) {
	select {
	case <-ctx.Done():
		return Message{}, ctx.Err()
	case result, ok := <-client.receive:
		if !ok {
			return Message{}, ErrAppServerClosed
		}
		return result.message, result.err
	}
}

func (client *Client) Call(ctx context.Context, method string, params, result any) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	client.nextID++
	id := client.nextID
	if err := client.send(struct {
		ID     uint64 `json:"id"`
		Method string `json:"method"`
		Params any    `json:"params,omitempty"`
	}{ID: id, Method: method, Params: params}); err != nil {
		return err
	}

	for {
		message, err := client.Next(ctx)
		if err != nil {
			return fmt.Errorf("%s: %w", method, err)
		}
		if message.Method != "" {
			if err := client.Dispatch(ctx, message); err != nil {
				return err
			}
			continue
		}
		var replyID uint64
		if json.Unmarshal(message.ID, &replyID) != nil || replyID != id {
			return errors.New("Codex returned an unexpected response ID")
		}
		if message.Error != nil {
			return fmt.Errorf("%s: %w", method, message.Error)
		}
		if result == nil {
			return nil
		}
		return json.Unmarshal(message.Result, result)
	}
}

func (client *Client) send(message any) error {
	err := client.input.Encode(message)
	if errors.Is(err, syscall.ECONNRESET) || errors.Is(err, syscall.EPIPE) || errors.Is(err, os.ErrClosed) || errors.Is(err, io.ErrClosedPipe) {
		return ErrAppServerClosed
	}
	return err
}

func (client *Client) Dispatch(ctx context.Context, message Message) error {
	if client.Handle != nil {
		return client.Handle(ctx, message)
	}
	return client.Reject(message)
}

func (client *Client) Reject(message Message) error {
	if len(message.ID) == 0 {
		return nil
	}
	return client.reply(message.ID, nil, &RPCError{Code: -32601, Message: "Unsupported server request"})
}

// Steer runs on the turn reader. Only an explicit rejection is safe to
// submit as a later turn. A transport error leaves admission uncertain.
func (client *Client) Steer(ctx context.Context, threadID, turnID, id string, input []map[string]any) (bool, error) {
	err := client.Call(ctx, "turn/steer", map[string]any{
		"threadId": threadID, "expectedTurnId": turnID, "clientUserMessageId": id, "input": input,
	}, nil)
	var rejected *RPCError
	if errors.As(err, &rejected) && rejected.Code == -32600 {
		return false, nil
	}
	return err == nil, err
}

// Turn waits for the App Server's terminal notification. Codex owns the
// model and tool rounds in between. The handler projects events into the UI.
func (client *Client) Turn(ctx context.Context, threadID string, params map[string]any, handle func(context.Context, Message) error) error {
	_, err := client.turn(ctx, nil, threadID, params, handle)
	return err
}

// InterruptibleTurn keeps the child thread alive after cancelling one answer.
// The caller must close the client if the interrupted turn cannot be drained.
func (client *Client) InterruptibleTurn(ctx, session context.Context, threadID string, params map[string]any, handle func(context.Context, Message) error) (bool, error) {
	return client.turn(ctx, session, threadID, params, handle)
}

type turnResult struct {
	ThreadID string
	Turn     struct {
		ID     string
		Status string
		Error  *struct{ Message string }
	}
}

func (result turnResult) err() error {
	if result.Turn.Status == "completed" {
		return nil
	}
	if result.Turn.Error != nil && result.Turn.Error.Message != "" {
		return fmt.Errorf("Codex turn ended: %s", result.Turn.Error.Message)
	}
	return fmt.Errorf("Codex turn ended: %s", result.Turn.Status)
}

// FollowGoalTurn drains a turn admitted by Codex's idle goal runtime. The
// idle hook runs after turn/completed and may decline to start another turn.
func (client *Client) FollowGoalTurn(ctx context.Context, threadID string, follow func() bool, started func(), handle func(context.Context, Message) error) (bool, error) {
	wait, cancel := context.WithTimeout(ctx, 2*time.Second)
	defer cancel()
	for follow() {
		message, err := client.Next(wait)
		if err != nil {
			if ctx.Err() == nil && errors.Is(err, context.DeadlineExceeded) {
				return false, nil
			}
			return false, err
		}
		if message.Method == "turn/started" {
			var event turnResult
			if err := json.Unmarshal(message.Params, &event); err != nil {
				return false, err
			}
			if event.ThreadID == threadID {
				started()
				if err := handle(ctx, message); err != nil {
					return true, err
				}
				var result turnResult
				result.Turn.ID = event.Turn.ID
				defer client.watchTurnCompletion(threadID, &result, handle)()
				if err := client.drainTurn(ctx, event.Turn.ID, &result); err != nil {
					return true, err
				}
				return true, result.err()
			}
		}
		if err := handle(ctx, message); err != nil {
			return false, err
		}
	}
	return false, nil
}

func (client *Client) watchTurnCompletion(threadID string, result *turnResult, handle func(context.Context, Message) error) func() {
	previous := client.Handle
	client.Handle = func(ctx context.Context, message Message) error {
		if message.Method == "turn/completed" {
			var event turnResult
			if err := json.Unmarshal(message.Params, &event); err != nil {
				return err
			}
			if event.ThreadID == threadID && (result.Turn.ID == "" || event.Turn.ID == result.Turn.ID) {
				*result = event
			}
		}
		return handle(ctx, message)
	}
	return func() { client.Handle = previous }
}

func (client *Client) drainTurn(ctx context.Context, turnID string, result *turnResult) error {
	var wake <-chan struct{}
	session := ctx
	if client.Steering != nil && turnID != "" {
		wake = client.Steering.Wake
		if client.Steering.Session != nil {
			session = client.Steering.Session
		}
	}
	done := ctx.Done()
	var deadline <-chan time.Time
	for result.Turn.Status == "" {
		select {
		case <-done:
			// A later goal step can lose its executor before the preceding
			// turn/completed reaches the reader. Drain notifications only.
			// A user stop or shutdown always preempts this grace period.
			if session.Err() != nil {
				return ctx.Err()
			}
			done, wake, deadline = session.Done(), nil, time.After(250*time.Millisecond)
		case <-deadline:
			return ctx.Err()
		case <-wake:
			if ctx.Err() != nil {
				continue
			}
			if err := client.Steering.Deliver(ctx, turnID); err != nil {
				return err
			}
		case incoming, ok := <-client.receive:
			if ctx.Err() != nil && (session.Err() != nil || !ok || incoming.err != nil || len(incoming.message.ID) != 0 || incoming.message.Method == "turn/started") {
				return ctx.Err()
			}
			if !ok {
				return ErrAppServerClosed
			}
			if incoming.err != nil {
				return incoming.err
			}
			if err := client.Dispatch(ctx, incoming.message); err != nil {
				return err
			}
		}
	}
	if ctx.Err() != nil && result.Turn.Status != "completed" {
		return ctx.Err()
	}
	return nil
}

func (client *Client) turn(ctx, session context.Context, threadID string, params map[string]any, handle func(context.Context, Message) error) (bool, error) {
	var result turnResult
	defer client.watchTurnCompletion(threadID, &result, handle)()
	params["threadId"] = threadID
	var started struct{ Turn struct{ ID string } }
	startContext := ctx
	if session != nil {
		var cancel context.CancelFunc
		startContext, cancel = context.WithTimeout(session, 10*time.Second)
		defer cancel()
	}
	if err := ctx.Err(); err != nil {
		return true, err
	}
	if err := client.Call(startContext, "turn/start", params, &started); err != nil {
		return false, err
	}
	if result.Turn.ID != started.Turn.ID {
		result = turnResult{}
		result.Turn.ID = started.Turn.ID
	}
	if result.Turn.Status == "" && client.Steering != nil && client.Steering.AfterStart != nil {
		if err := client.Steering.AfterStart(ctx); err != nil {
			return false, err
		}
	}
	if err := client.drainTurn(ctx, started.Turn.ID, &result); err != nil {
		if session == nil || ctx.Err() == nil || started.Turn.ID == "" {
			return false, err
		}
		interrupt, cancel := context.WithTimeout(session, 5*time.Second)
		defer cancel()
		if err := client.Call(interrupt, "turn/interrupt", map[string]string{
			"threadId": threadID, "turnId": started.Turn.ID,
		}, nil); err == nil && result.Turn.Status == "" {
			_ = client.drainTurn(interrupt, "", &result)
		}
		return result.Turn.Status != "", ctx.Err()
	}
	return true, result.err()
}

func (client *Client) Reply(id json.RawMessage, result any) error {
	return client.reply(id, result, nil)
}

func (client *Client) reply(id json.RawMessage, result any, failure *RPCError) error {
	return client.send(struct {
		ID     json.RawMessage `json:"id"`
		Result any             `json:"result,omitempty"`
		Error  *RPCError       `json:"error,omitempty"`
	}{ID: id, Result: result, Error: failure})
}
