package agent

import (
	"context"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/providers"
)

func TestShortChatUsesCustomInstructionsAndReferences(t *testing.T) {
	const additional = "Prefer product terminology."
	const reference = "The ventilation setting is called Air Exchange."
	provider := providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		if !strings.Contains(request.System, "use the native create_goal tool early") || strings.Contains(request.System, "private Zentrale chat") || !strings.Contains(request.System, additional) {
			t.Error("inference did not receive both built-in and additional instructions")
		}
		var search, read bool
		for _, tool := range request.Tools {
			search = search || tool.Name == "knowledge_search"
			read = read || tool.Name == "knowledge_read"
		}
		if !search || !read {
			t.Error("reference tools missing from configured short chat")
		}
		for _, message := range request.Messages {
			if message.Role == "tool" && message.CallID == "reference" {
				if !strings.Contains(message.Content, reference) {
					t.Errorf("missing passage in search result: %s", message.Content)
				}
				return providers.Result{Text: "Air Exchange", UsageKnown: true}, nil
			}
		}
		return providers.Result{
			Calls: []providers.Call{{
				ID: "reference", Name: "knowledge_search", Arguments: map[string]any{"query": "ventilation"},
			}},
			UsageKnown: true,
		}, nil
	})
	engine, _ := testEngine(t, nil)
	useCodexTestProvider(t, engine, provider)
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "reference-reader"))
	if err := engine.SaveShortChatSystemPrompt(additional); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.AddShortChatDocument(t.Context(), "Manual.txt", strings.NewReader(reference)); err != nil {
		t.Fatal(err)
	}
	if err := engine.Prompt(chat.ID, "What is the ventilation setting called?"); err != nil {
		t.Fatal(err)
	}
	if record := waitForAgent(t, engine, chat.ID); record.Status != "idle" {
		t.Fatalf("short chat did not finish: %+v", record)
	}
	messages := readBranchMessages(t, engine, chat.ID)
	if len(messages) != 3 || messages[1].Role != "tool" || messages[1].ToolName != "knowledge_search" ||
		!strings.Contains(messages[1].Wire, "ventilation") || !strings.Contains(messages[1].Content, reference) ||
		messages[2].Role != "assistant" {
		t.Fatalf("expected a tool step between the short-chat messages, got %+v", messages)
	}
	if err := engine.Store.Remove("message", messages[1].ID); err != nil {
		t.Fatal(err)
	}
	legacy := messages[1]
	parts := strings.SplitN(legacy.ID, ":", 3)
	if len(parts) != 3 || parts[0] != "codex-item" {
		t.Fatalf("expected live and historical rows to share a native item ID, got %q", legacy.ID)
	}
	legacy.ID = "codex-tool:previous-response:" + parts[2]
	if err := engine.Store.Save("message", legacy.ID, chat.ID, legacy); err != nil {
		t.Fatal(err)
	}
	restore := func() {
		t.Helper()
		if err := engine.Store.Patch("codex_thread", chat.ID, map[string]any{"activityImported": false}); err != nil {
			t.Fatal(err)
		}
		engine.RestoreCodexActivities(t.Context(), chat.ID)
		thread, err := engine.Store.CodexThread(chat.ID)
		if err != nil || !thread.ActivityImported {
			t.Fatalf("expected the Codex transcript to be restored, got %+v, %v", thread, err)
		}
	}
	restore()
	if rows := readBranchMessages(t, engine, chat.ID); len(rows) != 3 {
		t.Fatalf("restoring an older tool step added a duplicate: %+v", rows)
	}
	if err := engine.Store.Remove("message", legacy.ID); err != nil {
		t.Fatal(err)
	}
	restore()
	rows, err := engine.Store.TranscriptBefore(chat.ID, 10, messages[2].ID)
	if err != nil || len(rows) != 2 || rows[0]["id"] != messages[1].ID ||
		rows[0]["toolName"] != "knowledge_search" || !strings.Contains(rows[0]["wire"].(string), "ventilation") ||
		!strings.Contains(rows[0]["content"].(string), reference) {
		t.Fatalf("expected Codex's saved tool step before the reply, got %+v, %v", rows, err)
	}
}

func TestShortChatRejectsGoalsAndSubagents(t *testing.T) {
	store, err := datastore.Open(":memory:")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = store.Close() })
	engine := &Engine{Store: store}
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "short-chat-owner"))

	for _, name := range []string{"create_goal", "get_goal", "update_goal", "subagent", "teamwork"} {
		for _, tool := range engine.shortChatTools(chat.ID) {
			if tool.Name == name {
				t.Errorf("short chats advertise %s", name)
			}
		}
		if _, err := engine.shortChatTool(t.Context(), chat, providers.Call{Name: name}); err == nil {
			t.Errorf("short-chat dispatcher accepted %s", name)
		}
	}

}

func TestSideHonorsChangedVPNPolicyBeforeCallingTheProvider(t *testing.T) {
	engine, _ := testEngine(t, nil)
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "sidechat-owner"))
	session, err := engine.OpenSide(t.Context(), chat.ID)
	if err != nil {
		t.Fatal(err)
	}
	defer session.Close()
	if err := engine.SetConversationVPN(chat.ChatOwnerID, chat.ID, true); err != nil {
		t.Fatal(err)
	}
	engine.acquireVPN = nil
	if _, err := session.Ask("Look at the transcript", nil); err != ErrVPNRequired {
		t.Fatalf("missing VPN accepted: %v", err)
	}
	if session.client != nil {
		t.Fatal("worker started before checking VPN")
	}
}
