package agent

import (
	"strings"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func nextLiveResponse(t *testing.T, events <-chan domain.Event) domain.LiveResponse {
	t.Helper()
	return awaitLiveResponse(t, events, func(domain.LiveResponse) bool { return true })
}

func awaitLiveResponse(t *testing.T, events <-chan domain.Event, matches func(domain.LiveResponse) bool) domain.LiveResponse {
	t.Helper()
	timeout := time.NewTimer(2 * time.Second)
	defer timeout.Stop()

	for {
		select {
		case event, ok := <-events:
			if !ok {
				t.Fatal("live subscription closed")
			}

			if event.Type == "response" {
				var response domain.LiveResponse
				if err := decode(event.Data, &response); err != nil {
					t.Fatal(err)
				}

				if matches(response) {
					return response
				}
			}
		case <-timeout.C:
			t.Fatal("no matching live response")
		}
	}
}

func TestLiveResponsesAreTransientOrderedAndRecoverable(t *testing.T) {
	engine, agent := testEngine(t, nil)
	events, unsubscribe := engine.Subscribe()
	defer unsubscribe()

	writer := engine.beginResponse(agent.ID)
	start := nextLiveResponse(t, events)
	if !start.Snapshot || start.Text != "" || start.Status != "running" {
		t.Fatal(start)
	}

	for range 100 {
		writer.append("é🙂")
	}

	delta := nextLiveResponse(t, events)
	if delta.Snapshot ||
		delta.Delta != strings.Repeat("é🙂", 100) ||
		delta.Revision != 1 ||
		delta.Text != "" {
		t.Fatal(delta)
	}

	reconnected, closeReconnect := engine.Subscribe()
	defer closeReconnect()

	snapshot := nextLiveResponse(t, reconnected)
	if snapshot.Text != delta.Delta || !snapshot.Snapshot || snapshot.Revision != 1 {
		t.Fatal(snapshot)
	}

	writer.append(" tail")
	writer.finish("completed", snapshot.Text+" tail")
	end := nextLiveResponse(t, events)
	if end.Status != "completed" || end.Text != snapshot.Text+" tail" || !end.Snapshot {
		t.Fatal(end)
	}

	rows, err := engine.Store.Events(0, 500)
	if err != nil {
		t.Fatal(err)
	}

	for _, event := range rows {
		if event.Type == "response" {
			t.Fatal("token frames were persisted to the database")
		}
	}

	engine.mu.Lock()
	remaining := len(engine.liveResponses)
	engine.mu.Unlock()

	if remaining != 0 {
		t.Fatal("finished draft retained", remaining)
	}
}
