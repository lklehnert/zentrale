package codexproxy

import (
	"context"
	"encoding/json"
	"errors"
	"testing"
	"time"
)

// Simulate loss of the executor while the App Server has already completed
// the turn. No second RPC or steering request may start during shutdown.
func TestTurnCompletionAfterExecutorExit(t *testing.T) {
	for _, test := range []struct {
		name                   string
		stop, request, missing bool
	}{
		{name: "in flight completion"},
		{name: "explicit stop", stop: true},
		{name: "tool request", request: true},
		{name: "missing completion", missing: true},
	} {
		t.Run(test.name, func(t *testing.T) {
			session, stop := context.WithCancel(t.Context())
			defer stop()
			workspace, exit := context.WithCancel(session)
			exit()
			if test.stop {
				stop()
			}
			stream := make(chan readResult)
			client := Client{receive: stream, Steering: &TurnSteering{Session: session}}
			result := turnResult{}
			result.Turn.ID = "turn"
			completed := false
			defer client.watchTurnCompletion("chat", &result, func(_ context.Context, m Message) error {
				if len(m.ID) > 0 || session.Err() != nil {
					t.Fatal("dispatched after cancellation", m.Method)
				}
				completed = m.Method == "turn/completed"
				return nil
			})()
			if !test.missing {
				go func() {
					for _, m := range []Message{
						{Method: "thread/tokenUsage/updated"},
						{Method: "turn/completed", Params: json.RawMessage(`{"threadId":"chat","turn":{"id":"turn","status":"completed"}}`)},
					} {
						if test.request {
							m.ID = json.RawMessage("1")
							m.Method = "item/tool/call"
						}
						select {
						case <-session.Done():
							return
						case stream <- readResult{message: m}:
						}
					}
				}()
			}
			start := time.Now()
			err := client.drainTurn(workspace, "turn", &result)
			if test.stop || test.request || test.missing {
				if !errors.Is(err, context.Canceled) || completed {
					t.Fatalf("unconfirmed completion: %v %v", err, completed)
				}
			} else if err != nil || !completed || result.err() != nil {
				t.Fatalf("lost completion: %v %+v", err, result)
			}
			if time.Since(start) > 2*time.Second {
				t.Fatal("unbounded drain")
			}
		})
	}
}
