package agent

import (
	"encoding/json"
	"strings"
	"testing"
	"time"
	"unicode/utf8"

	"github.com/lklehnert/zentrale/codexproxy"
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

	writer := engine.beginResponse(agent.ID, NewID(), "")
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

func TestChatPreviewIsTransientAndClearedOnDiscard(t *testing.T) {
	engine, record := testEngine(t, nil)
	events, closeEvents := engine.Subscribe()
	defer closeEvents()
	next := func(events <-chan domain.Event) domain.LiveResponse {
		t.Helper()
		for {
			select {
			case event := <-events:
				if event.Type == "response_reset" {
					continue
				}
				var frame domain.LiveResponse
				if event.Type != "response_preview" || event.ID != 0 || decode(event.Data, &frame) != nil || !frame.Preview {
					t.Fatal(event)
				}
				return frame
			case <-time.After(2 * time.Second):
				t.Fatal("no preview")
			}
		}
	}
	appendText, discard := engine.beginChatPreview(record.ID)
	start := next(events)
	appendText("provisional")
	if frame := next(events); frame.Delta != "provisional" || frame.ID != start.ID || frame.Snapshot {
		t.Fatal(frame)
	}
	reconnected, cancel := engine.Subscribe()
	defer cancel()
	if frame := next(reconnected); !frame.Snapshot || frame.Text != "provisional" {
		t.Fatal(frame)
	}
	discard()
	if frame := next(events); frame.Status == "running" || frame.Text != "" || frame.Delta != "" {
		t.Fatal(frame)
	}
	appendText("late")
	engine.mu.Lock()
	defer engine.mu.Unlock()
	if len(engine.liveResponses) != 0 {
		t.Fatal("discarded text still visible")
	}
}

func TestCodexStreamsEachAssistantItemSeparately(t *testing.T) {
	engine, record := testEngine(t, nil)
	turn := &codexTurnProjection{engine: engine, record: record, threadID: "thread", running: true}
	events, unsubscribe := engine.Subscribe()
	defer unsubscribe()

	send := func(method string, fields map[string]any) {
		t.Helper()
		fields["threadId"], fields["turnId"] = turn.threadID, "turn"
		event := codexproxy.Message{Method: method, Params: json.RawMessage(JSON(fields))}
		if err := turn.handle(t.Context(), event); err != nil {
			t.Fatal(err)
		}
	}
	stream := func(item, text, phase string) {
		t.Helper()
		send("item/agentMessage/delta", map[string]any{"itemId": item, "delta": text})
		start := nextLiveResponse(t, events)
		if start.ID != "codex:thread:turn:"+item || start.Text != "" || !start.Snapshot {
			t.Fatalf("the item did not start its own draft: %+v", start)
		}
		delta := nextLiveResponse(t, events)
		if delta.ID != start.ID || delta.Delta != text {
			t.Fatalf("the draft received text from another item: %+v", delta)
		}
		send("item/completed", map[string]any{"item": map[string]string{
			"type": "agentMessage", "id": item, "text": text, "phase": phase,
		}})
	}
	assertCompleted := func(item, text string) {
		t.Helper()
		response := nextLiveResponse(t, events)
		if response.ID != "codex:thread:turn:"+item || response.Status != "completed" || response.Text != text {
			t.Fatalf("incorrect completed draft: %+v", response)
		}
	}
	stream("first", "First update.", "")
	send("item/started", map[string]any{"item": map[string]string{
		"type": "commandExecution", "id": "command", "command": "git status",
	}})
	assertCompleted("first", "First update.")
	send("item/completed", map[string]any{"item": map[string]string{
		"type": "commandExecution", "id": "command", "status": "completed",
	}})
	stream("second", "Second update.", "commentary")
	assertCompleted("second", "Second update.")
	stream("final", "Finished.", "final_answer")
	if err := turn.completeResponse(true); err != nil {
		t.Fatal(err)
	}
	assertCompleted("final", "Finished.")

	history := readBranchMessages(t, engine, record.ID)
	want := []string{"codex:thread:turn:first", "codex-item:turn:command", "codex:thread:turn:second", "codex:thread:turn:final"}
	if len(history) != len(want) {
		t.Fatalf("unexpected timeline: %+v", history)
	}
	for i, entry := range history {
		if entry.ID != want[i] {
			t.Fatalf("timeline entry %d has ID %q, want %q", i, entry.ID, want[i])
		}
	}
}

func TestCodexReasoningPreviewUsesOnlyVisibleContent(t *testing.T) {
	engine, record := testEngine(t, nil)
	turn := &codexTurnProjection{engine: engine, record: record, threadID: "thread", running: true}
	defer turn.finishReasoning()
	events, unsubscribe := engine.Subscribe()
	defer unsubscribe()
	send := func(method string, fields string) {
		t.Helper()
		if err := turn.handle(t.Context(), codexproxy.Message{
			Method: method, Params: json.RawMessage(`{"threadId":"thread","turnId":"turn",` + fields + `}`),
		}); err != nil {
			t.Fatal(err)
		}
	}
	send("item/completed", `"item":{"type":"reasoning","id":"opaque","encryptedContent":"ciphertext"}`)
	if turn.reasoning != nil {
		t.Fatal("an opaque item started a preview")
	}
	send("item/reasoning/textDelta", `"itemId":"plain","contentIndex":0,"delta":`+JSON(strings.Repeat("é🙂", 100)+"latest words"))
	plain := nextLiveResponse(t, events)
	if plain.Reasoning != "text" || !plain.Snapshot || !utf8.ValidString(plain.Text) ||
		len(plain.Text) > reasoningPreviewBytes || !strings.HasSuffix(plain.Text, "latest words") {
		t.Fatalf("unexpected reasoning window: %+v", plain)
	}
	// An item can supply a summary only when it completes.
	send("item/completed", `"item":{"type":"reasoning","id":"summary","summary":["Visible summary."],"encryptedContent":"ciphertext"}`)
	summary := awaitLiveResponse(t, events, func(frame domain.LiveResponse) bool {
		return frame.Reasoning == "summary"
	})
	if summary.Text != "Visible summary." {
		t.Fatal(summary)
	}
	send("item/reasoning/summaryTextDelta", `"itemId":"summary","summaryIndex":1,"delta":"New section."`)
	section := awaitLiveResponse(t, events, func(frame domain.LiveResponse) bool {
		return frame.Reasoning == "summary" && frame.Status == "running"
	})
	if section.ID == summary.ID || section.Text != "New section." {
		t.Fatal(section)
	}
	send("item/agentMessage/delta", `"itemId":"answer","delta":"Answer."`)
	end := nextLiveResponse(t, events)
	if end.ID != section.ID || end.Status != "completed" || end.Text != "" {
		t.Fatal(end)
	}
	send("item/completed", `"item":{"type":"agentMessage","id":"answer","text":"Answer."}`)
	if err := turn.completeResponse(true); err != nil {
		t.Fatal(err)
	}
	history := readBranchMessages(t, engine, record.ID)
	if len(history) != 1 || history[0].Content != "Answer." {
		t.Fatalf("reasoning mixed into the transcript: %+v", history)
	}
}
