package codexproxy

import (
	"bufio"
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os/exec"
	"strings"
	"time"
)

//go:embed version
var version string

func Version() string { return strings.TrimSpace(version) }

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

// Client is owned by one chat worker. That worker can answer server requests
// from its event handler while waiting for an RPC reply or turn to complete.
type Client struct {
	command       *exec.Cmd
	cancel        context.CancelFunc
	closeEndpoint func()
	stdin         io.WriteCloser
	input         *json.Encoder
	receive       chan readResult
	nextID        uint64
	Handle        func(context.Context, Message) error
}

func Start(ctx context.Context, binary, workdir string, environment []string, experimental bool) (*Client, error) {
	lifetime, cancel := context.WithCancel(ctx)
	command := exec.CommandContext(lifetime, binary, "app-server")
	command.Dir = workdir
	command.Env = environment
	stdin, err := command.StdinPipe()
	if err != nil {
		cancel()
		return nil, err
	}
	stdout, err := command.StdoutPipe()
	if err != nil {
		cancel()
		stdin.Close()
		return nil, err
	}
	if err := command.Start(); err != nil {
		cancel()
		stdin.Close()
		stdout.Close()
		return nil, fmt.Errorf("start Codex App Server: %w", err)
	}
	client := &Client{
		command: command, cancel: cancel, stdin: stdin, input: json.NewEncoder(stdin),
		receive: make(chan readResult),
	}
	go client.read(lifetime, stdout)
	initialize := map[string]any{
		"clientInfo":   map[string]string{"name": "zentrale", "version": "1"},
		"capabilities": map[string]bool{"experimentalApi": experimental},
	}
	if err := client.Call(ctx, "initialize", initialize, nil); err != nil {
		client.Close()
		return nil, err
	}
	if err := client.input.Encode(Message{Method: "initialized"}); err != nil {
		client.Close()
		return nil, err
	}
	return client, nil
}

func (client *Client) Close() {
	if client.closeEndpoint != nil {
		defer client.closeEndpoint()
	}
	_ = client.stdin.Close()
	stop := time.AfterFunc(5*time.Second, client.cancel)
	_ = client.command.Wait()
	stop.Stop()
	client.cancel()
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
		deliver(readResult{err: err})
	}
}

func (client *Client) Next(ctx context.Context) (Message, error) {
	select {
	case <-ctx.Done():
		return Message{}, ctx.Err()
	case result, ok := <-client.receive:
		if !ok {
			return Message{}, io.ErrUnexpectedEOF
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
	if err := client.input.Encode(struct {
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
	readContext := wait
	running := false
	for running || follow() {
		message, err := client.Next(readContext)
		if err != nil {
			if !running && ctx.Err() == nil && errors.Is(err, context.DeadlineExceeded) {
				return false, nil
			}
			return running, err
		}
		switch message.Method {
		case "turn/started", "turn/completed":
			var event turnResult
			if err := json.Unmarshal(message.Params, &event); err != nil {
				return running, err
			}
			if event.ThreadID == threadID {
				if message.Method == "turn/completed" && running {
					return true, event.err()
				}
				if message.Method == "turn/started" && !running {
					running, readContext = true, ctx
					cancel()
					started()
				}
			}
		}
		if err := handle(ctx, message); err != nil {
			return running, err
		}
	}
	return false, nil
}

func (client *Client) turn(ctx, session context.Context, threadID string, params map[string]any, handle func(context.Context, Message) error) (bool, error) {
	var result turnResult
	client.Handle = func(ctx context.Context, message Message) error {
		if message.Method == "turn/completed" {
			var event turnResult
			if err := json.Unmarshal(message.Params, &event); err != nil {
				return err
			}
			if event.ThreadID == threadID {
				result = event
			}
		}
		return handle(ctx, message)
	}
	defer func() { client.Handle = nil }()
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
	drain := func(ctx context.Context) error {
		for result.Turn.Status == "" {
			message, err := client.Next(ctx)
			if err != nil {
				return err
			}
			if err := client.Dispatch(ctx, message); err != nil {
				return err
			}
		}
		return nil
	}
	if err := drain(ctx); err != nil {
		if session == nil || ctx.Err() == nil || started.Turn.ID == "" {
			return false, err
		}
		interrupt, cancel := context.WithTimeout(session, 5*time.Second)
		defer cancel()
		if err := client.Call(interrupt, "turn/interrupt", map[string]string{
			"threadId": threadID, "turnId": started.Turn.ID,
		}, nil); err == nil && result.Turn.Status == "" {
			_ = drain(interrupt)
		}
		return result.Turn.Status != "", ctx.Err()
	}
	return true, result.err()
}

func (client *Client) Reply(id json.RawMessage, result any) error {
	return client.reply(id, result, nil)
}

func (client *Client) reply(id json.RawMessage, result any, failure *RPCError) error {
	return client.input.Encode(struct {
		ID     json.RawMessage `json:"id"`
		Result any             `json:"result,omitempty"`
		Error  *RPCError       `json:"error,omitempty"`
	}{ID: id, Result: result, Error: failure})
}
