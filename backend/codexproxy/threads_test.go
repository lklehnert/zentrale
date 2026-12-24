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

type historyContent struct {
	Type string `json:"type"`
	Text string `json:"text"`
}

type historyItem struct {
	Type    string           `json:"type"`
	Role    string           `json:"role"`
	Content []historyContent `json:"content"`
}

func historyMessage(role, text string) historyItem {
	contentType := "input_text"
	if role == "assistant" {
		contentType = "output_text"
	}
	return historyItem{
		Type: "message", Role: role,
		Content: []historyContent{{Type: contentType, Text: text}},
	}
}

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
		return json.Unmarshal(params.(map[string]any)["items"].(json.RawMessage), &rpc.items)
	}
	return nil
}

func TestMigrationPublishesOnlyACompleteBinding(t *testing.T) {
	store, err := datastore.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	chat := Chat{Record: domain.Agent{ID: "existing", Role: "main"}, ProviderID: "provider", FirstInputID: "next", HistoryBytes: 24 * 1024}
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
	rpc := &testRPC{}
	input, _ := json.Marshal([]domain.Message{
		{Role: "user", Content: strings.Repeat("Ä", 2048)},
		{Role: "assistant", Content: "Recent answer"},
	})
	if err := Seed(t.Context(), rpc, "sample", input, "Prior work", 200); err != nil {
		t.Fatal(err)
	}
	items := rpc.items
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

func TestSeedReadsOnlyDialogue(t *testing.T) {
	store, err := datastore.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	defer store.Close()
	for _, m := range []domain.Message{
		{ID: "a", AgentID: "chat", Role: "user", Content: "read", Wire: "sensitive-wire", Attachments: []domain.Attachment{{Name: "Ä.txt", ID: "f", Path: "sensitive-path", MachineID: "sensitive-host"}}},
		{ID: "b", AgentID: "chat", Role: "assistant", Content: "ok"},
		{ID: "c", AgentID: "chat", Role: "tool", Content: "sensitive-tool"},
		{ID: "d", AgentID: "other", Role: "user", Content: "sensitive-other-chat"},
		{ID: "next", AgentID: "chat", Role: "user", Content: "sensitive-next-input"},
	} {
		if err := store.Save("message", m.ID, m.AgentID, m); err != nil {
			t.Fatal(err)
		}
	}
	before := store.ReadQueryCount()
	raw, err := store.CodexChatHistory(t.Context(), "chat", "next")
	if err != nil || store.ReadQueryCount()-before != 1 || strings.Contains(string(raw), "sensitive") {
		t.Fatalf("dialogue %s, error %v", raw, err)
	}
	rpc := &testRPC{}
	if err := Seed(t.Context(), rpc, "trial", raw, "", 1000); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(rpc.items, []historyItem{
		historyMessage("user", "read\n[Historical Zentrale attachment \"Ä.txt\", ID \"f\"]"),
		historyMessage("assistant", "ok"),
	}) {
		t.Fatalf("dialogue: %+v, snapshot: %s", rpc.items, raw)
	}
	for _, id := range []string{"d", "b", "absent"} {
		if _, err := store.CodexChatHistory(t.Context(), "chat", id); !errors.Is(err, sql.ErrNoRows) {
			t.Fatalf("invalid boundary %q: %v", id, err)
		}
	}
}
