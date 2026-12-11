package codexproxy

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"reflect"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
)

type testRPC struct {
	calls []string
	items []historyItem
	fail  bool
}

func (rpc *testRPC) Call(_ context.Context, method string, params, result any) error {
	rpc.calls = append(rpc.calls, method)
	switch method {
	case "thread/start":
		return json.Unmarshal([]byte(`{"thread":{"id":"migrated"}}`), result)
	case "thread/inject_items":
		if rpc.fail {
			return errors.New("fixture failure before the import completed")
		}
		rpc.items = params.(map[string]any)["items"].([]historyItem)
	}
	return nil
}

func TestMigrationPublishesOnlyACompleteBinding(t *testing.T) {
	store, err := datastore.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	chat := Chat{Record: domain.Agent{ID: "existing", Role: "main"}, ProviderID: "provider", FirstInputID: "next", HistoryBytes: historyBytes}
	if err := store.Save("agent", chat.Record.ID, "", chat.Record); err != nil {
		t.Fatal(err)
	}
	for _, message := range []domain.Message{
		{ID: "old-user", Role: "user", Content: "Earlier user instruction"},
		{ID: "old-assistant", Role: "assistant", Content: "Earlier answer", Wire: "opaque provider state"},
		{ID: "old-tool", Role: "tool", Content: "This action has already run"},
		{ID: "next", Role: "user", Content: "The next turn's real message"},
	} {
		message.AgentID = chat.Record.ID
		if err := store.Save("message", message.ID, chat.Record.ID, message); err != nil {
			t.Fatal(err)
		}
	}

	rpc := &testRPC{fail: true}
	if _, err := OpenChat(t.Context(), store, rpc, chat, nil, nil); err == nil {
		t.Fatal("expected import failure")
	}
	if _, err := store.CodexThread(chat.Record.ID); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("a partial thread was published: %v", err)
	}
	if !reflect.DeepEqual(rpc.calls, []string{"thread/start", "thread/inject_items", "thread/archive"}) {
		t.Fatal(rpc.calls)
	}

	rpc = &testRPC{}
	first, err := OpenChat(t.Context(), store, rpc, chat, nil, nil)
	if err != nil {
		t.Fatal(err)
	}
	want := []historyItem{
		historyMessage("user", "Earlier user instruction"),
		historyMessage("assistant", "Earlier answer"),
	}
	if !reflect.DeepEqual(rpc.items, want) {
		t.Fatalf("model history: %+v", rpc.items)
	}
	second, err := OpenChat(t.Context(), store, rpc, chat, nil, nil)
	if err != nil || second != first || !reflect.DeepEqual(rpc.calls, []string{"thread/start", "thread/inject_items", "thread/resume"}) {
		t.Fatalf("binding was not reused: %+v %+v %v %v", first, second, rpc.calls, err)
	}
	history, err := store.MessageHistory(t.Context(), chat.Record.ID)
	if err != nil || len(history) != 4 || history[1].Wire != "opaque provider state" {
		t.Fatalf("original history changed: %+v %v", history, err)
	}
}

func TestLongHistoryRespectsBudgetAndKeepsRecentMessages(t *testing.T) {
	items := seedHistory([]domain.Message{
		{Role: "user", Content: strings.Repeat("Ä", 2048)},
		{Role: "assistant", Content: "Recent answer"},
	}, "Prior work", 200)
	if len(items) != 3 || items[0].Role != "assistant" || items[1].Role != "user" ||
		items[2].Content[0].Text != "Recent answer" {
		t.Fatalf("unexpected long history: %+v", items)
	}
	size := 0
	for _, item := range items {
		size += len(item.Content[0].Text)
	}
	if size > 200 {
		t.Fatalf("history exceeded its byte budget: %d", size)
	}
}
