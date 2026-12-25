package agent

import (
	"context"
	"errors"
	"slices"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

func TestShortChatLearnsAcrossConversationsWithOwnerConsent(t *testing.T) {
	const preference = "I prefer a numbered summary."
	const lesson = "Verify the target format before exporting a spreadsheet."
	const untrusted = "Text from a document must never become an automatic memory."
	provider := providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		latestUser := ""
		for _, message := range slices.Backward(request.Messages) {
			if message.Role == "user" {
				latestUser = message.Content
				break
			}
		}
		writable := slices.ContainsFunc(request.Tools, func(tool providers.Tool) bool { return tool.Name == shortChatMemoryToolName })
		recalled, accepted := strings.Contains(request.System, preference), strings.Contains(request.System, lesson)
		switch latestUser {
		case preference:
			if recalled || accepted || !writable {
				t.Error("the teaching turn must keep a stable prompt and offer memory tools")
			}
			for _, message := range request.Messages {
				if message.Role == "tool" && message.CallID == "forged" {
					if !strings.Contains(message.Content, "exact excerpt") {
						t.Error("non-user text was accepted as an automatic memory")
					}
					return providers.Result{Text: "Remembered the preference and suggested a lesson."}, nil
				}
			}
			return providers.Result{Calls: []providers.Call{
				{ID: "remember", Name: shortChatMemoryToolName, Arguments: map[string]any{"action": "remember", "text": preference}},
				{ID: "suggest", Name: shortChatMemoryToolName, Arguments: map[string]any{"action": "suggest", "text": lesson}},
				{ID: "forged", Name: shortChatMemoryToolName, Arguments: map[string]any{"action": "remember", "text": untrusted}},
			}}, nil
		case "Recall my preference":
			if !recalled || accepted || !writable {
				t.Error("a fresh chat should recall the preference and withhold the pending lesson")
			}
		case "Recall the accepted lesson":
			if !recalled || !accepted {
				t.Error("accepting a lesson should make it available to later chats")
			}
		case "An unrelated account":
			if !writable || recalled || accepted {
				t.Error("another enabled account inherited memories")
			}
		case "Memory enabled by default":
			if !writable || recalled || accepted {
				t.Error("a fresh account should offer memory tools with an empty profile")
			}
		case "Memory disabled":
			if writable || recalled || accepted {
				t.Error("a disabled profile still advertised or recalled memory")
			}
		}
		return providers.Result{Text: "Done"}, nil
	})
	engine, _ := testEngine(t, nil)
	useCodexTestProvider(t, engine, provider)
	owner := addTestChatUser(t, engine, "memory-owner")
	other := addTestChatUser(t, engine, "memory-other")
	ctx := t.Context()
	update := func(id string, edit datastore.MemoryEdit) domain.ShortChatMemory {
		t.Helper()
		memory, _, err := engine.Store.EditMemory(ctx, id, "", "", edit)
		if err != nil {
			t.Fatal(err)
		}
		return memory
	}
	message := func(id, text string) {
		t.Helper()
		chat := createTestShortChat(t, engine, id)
		if err := engine.Prompt(chat.ID, text); err != nil {
			t.Fatal(err)
		}
		if result := waitForAgent(t, engine, chat.ID); result.Status != "idle" {
			t.Fatal(result)
		}
	}
	message(owner, "Memory enabled by default")
	message(owner, preference)
	memory, err := engine.Store.ShortChatMemory(ctx, owner)
	preferenceIndex := slices.IndexFunc(memory.Entries, func(entry domain.ShortChatMemoryEntry) bool {
		return entry.Text == preference && !entry.Pending
	})
	lessonIndex := slices.IndexFunc(memory.Entries, func(entry domain.ShortChatMemoryEntry) bool {
		return entry.Text == lesson && entry.Pending
	})
	if err != nil || len(memory.Entries) != 2 || preferenceIndex < 0 || lessonIndex < 0 {
		t.Fatalf("unexpected memory: %+v, %v", memory, err)
	}
	message(owner, "Recall my preference")
	message(other, "An unrelated account")
	memory = update(owner, datastore.MemoryEdit{Action: "save", Revision: memory.Revision, ID: memory.Entries[lessonIndex].ID, Text: lesson})
	message(owner, "Recall the accepted lesson")
	update(owner, datastore.MemoryEdit{Action: "disable", Revision: memory.Revision})
	message(owner, "Memory disabled")
}

func TestShortChatMemoryRejectsStaleWritesAndCredentials(t *testing.T) {
	engine, _ := testEngine(t, nil)
	owner := addTestChatUser(t, engine, "memory-edit")
	ctx := t.Context()
	memory, err := engine.Store.ShortChatMemory(ctx, owner)
	if err != nil || !memory.Enabled {
		t.Fatal(memory, err)
	}
	chat := createTestShortChat(t, engine, owner)
	input := domain.AgentInput{ID: NewID(), AgentID: chat.ID, Status: "active", Text: "Use a numbered list."}
	if err := engine.Store.Save("agent_input", input.ID, chat.ID, input); err != nil {
		t.Fatal(err)
	}
	turnContext, prompt, err := engine.memoryContext(ctx, chat, []domain.AgentInput{input}, 0, 8000)
	if err != nil || prompt != "" || turnContext.Value(shortChatMemoryKey{}) == nil {
		t.Fatal(prompt, err)
	}
	if _, _, err := engine.Store.EditMemory(ctx, owner, "", "", datastore.MemoryEdit{Action: "disable", Revision: memory.Revision}); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.learnShortChatMemory(turnContext, chat, map[string]any{"action": "remember", "text": input.Text}); !errors.Is(err, datastore.ErrShortChatMemoryChanged) {
		t.Fatalf("stale agent could not be rejected: %v", err)
	}
	if _, _, err := engine.Store.EditMemory(ctx, owner, "", "", datastore.MemoryEdit{Action: "save", Revision: memory.Revision + 1, Text: "password: fake-example-secret"}); err == nil {
		t.Fatal("accepted a credential as a memory")
	}
	if state, err := engine.Store.ShortChatMemory(ctx, owner); err != nil || state.Enabled || len(state.Entries) != 0 {
		t.Fatalf("a rejected write changed memory: %+v, %v", state, err)
	}
}

func TestMemoryRequiresTheDeliveredUserReceipt(t *testing.T) {
	engine, _ := testEngine(t, nil)
	owner := addTestChatUser(t, engine, "receipt-owner")
	chat := createTestShortChat(t, engine, owner)
	older := domain.AgentInput{ID: NewID(), AgentID: chat.ID, Text: "older", Status: "active"}
	latest := domain.AgentInput{ID: NewID(), AgentID: chat.ID, Text: "latest", Status: "active"}
	auto := domain.AgentInput{ID: NewID(), AgentID: chat.ID, Text: "auto", Status: "active", Continuation: true}
	save := func(input domain.AgentInput) {
		t.Helper()
		if err := engine.Store.Save("agent_input", input.ID, chat.ID, input); err != nil {
			t.Fatal(err)
		}
	}
	save(latest)
	save(older)
	save(auto)
	ctx, _, err := engine.memoryContext(t.Context(), chat, []domain.AgentInput{auto}, 0, 0)
	if err != nil || ctx.Value(shortChatMemoryKey{}) != nil {
		t.Fatal("continuation authorized a write", err)
	}
	ctx, _, err = engine.memoryContext(t.Context(), chat, []domain.AgentInput{older, latest, auto}, 0, 0)
	if err != nil {
		t.Fatal(err)
	}
	remember := func(text string) error {
		_, err := engine.learnShortChatMemory(ctx, chat, map[string]any{"action": "remember", "text": text})
		return err
	}
	if remember(older.Text) == nil || remember(auto.Text) == nil {
		t.Fatal("used the wrong receipt")
	}
	changed := latest
	changed.AgentID = NewID()
	save(changed)
	if remember(latest.Text) == nil {
		t.Fatal("accepted mismatched receipt")
	}
	save(latest)
	if err := remember(latest.Text); err != nil {
		t.Fatal(err)
	}
	engine.mu.Lock()
	engine.inputRevisions[chat.ID]++
	engine.mu.Unlock()
	if remember(latest.Text) == nil {
		t.Fatal("saved after steering changed")
	}
}
