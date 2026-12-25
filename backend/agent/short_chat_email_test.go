package agent

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/mailbox"
	"github.com/lklehnert/zentrale/providers"
)

func TestShortChatEmailUsesPrivateChatAndExactFinalTurn(t *testing.T) {
	if os.Getenv("ZENTRALE_CODEX_INTEGRATION") == "" {
		t.Skip("requires the pinned Codex binary and loopback HTTP")
	}
	const modelID = "~deepseek/deepseek-flash-latest"
	var requests atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/v1/responses" {
			http.NotFound(w, r)
			return
		}
		var request struct{ Input json.RawMessage }
		if err := json.NewDecoder(r.Body).Decode(&request); err != nil {
			t.Error(err)
			http.Error(w, "bad fixture request", http.StatusBadRequest)
			return
		}
		step := requests.Add(1)
		text := "Private follow-up"
		if step == 1 {
			input := string(request.Input)
			if !strings.Contains(input, "Keep the final answer concise") || strings.Contains(input, "mail@example.org") {
				t.Error("the incoming turn is missing its format hint or discloses its transport")
			}
			if !strings.Contains(input, "source.txt") {
				t.Error("the input omitted the incoming attachment")
			}
			text = "First reply"
		}
		responseID := fmt.Sprintf("mail-response-%d", step)
		w.Header().Set("Content-Type", "text/event-stream")
		for _, event := range []map[string]any{
			{"type": "response.created", "response": map[string]any{"id": responseID}},
			{"type": "response.output_item.done", "item": map[string]any{
				"type": "message", "role": "assistant", "id": fmt.Sprintf("mail-reply-%d", step),
				"content": []map[string]string{{"type": "output_text", "text": text}},
			}},
			{"type": "response.completed", "response": map[string]any{"id": responseID}},
		} {
			fmt.Fprintf(w, "data: %s\n\n", JSON(event))
		}
	}))
	defer server.Close()
	engine, _ := testEngine(t, providers.New())
	if err := engine.Store.Patch("provider", "main-provider", map[string]any{
		"kind": "openrouter", "baseUrl": server.URL + "/v1", "credential": "fixture",
	}); err != nil {
		t.Fatal(err)
	}
	model := domain.LanguageModel{ID: modelID, ProviderID: "main-provider", Name: "DeepSeek Flash", ContextWindow: 128000, PricesKnown: true}
	if err := engine.Store.PublishModels(model.ProviderID, model, domain.LanguageModel{ID: "test", ProviderID: model.ProviderID, ContextWindow: 128000}); err != nil {
		t.Fatal(err)
	}
	main := domain.ModelChoice{ProviderID: model.ProviderID, ModelID: model.ID}
	reviewer := domain.ModelChoice{ProviderID: model.ProviderID, ModelID: "test"}
	if err := engine.SaveModelPresetPolicy(ChatModels, ModelPresetPolicy{
		Presets: []domain.ModelChoice{main, reviewer}, Defaults: domain.ModelDefaults{Main: main, Approver: reviewer},
	}); err != nil {
		t.Fatal(err)
	}
	owner := addTestChatUser(t, engine, "mail-user")
	settings := ShortChatEmailSettings{
		Protocol: "imap", Endpoint: "localhost:993", Username: "chat", AuthService: "mx.example.org",
		AllowedDomains: []string{"example.org"}, AliasesOnly: true, Aliases: []ShortChatEmailAlias{{"mail@example.org", "mail-user"}},
		SMTP: "localhost:465", SMTPSecurity: "tls", From: "chat@example.org",
	}
	// Use the worker's internal entry point to control when mail is accepted
	// without opening external mail connections in the test.
	password := "private-token"
	if _, err := engine.SaveShortChatEmailSettings(settings, &password, nil); err != nil {
		t.Fatal(err)
	}
	config, err := engine.shortChatEmailConfig()
	if err != nil {
		t.Fatal(err)
	}
	config.Enabled = true
	if err := engine.Store.SetCredential(shortChatEmailCredential, []byte(JSON(config))); err != nil {
		t.Fatal(err)
	}
	id := shortChatEmailInputPrefix + shortChatEmailDigest(config.scope(), "receipt-1")
	msg := mailbox.Message{From: "mail@example.org", Subject: "Question", Text: "Question", Files: []mailbox.File{{Name: "source.txt", Data: []byte("source")}}}
	for range 2 {
		if err := engine.acceptShortChatEmail(config, id, msg); err != nil {
			t.Fatal(err)
		}
	}
	var receipt shortChatEmail
	if err := engine.Store.Load(datastore.ShortChatEmailKind, id, &receipt); err != nil {
		t.Fatal(err)
	}
	chat := waitForAgent(t, engine, receipt.ChatID)
	if chat.ChatOwnerID != owner || chat.ProjectID != "" || chat.Status != "idle" {
		t.Fatalf("unexpected conversation: %+v", chat)
	}
	if err := engine.Store.Load(datastore.ShortChatEmailKind, id, &receipt); err != nil || receipt.Status != "ready" || receipt.FinalID == "" {
		t.Fatalf("missing linked final response: %+v, %v", receipt, err)
	}
	if err := engine.Prompt(chat.ID, "Private subsequent question"); err != nil {
		t.Fatal(err)
	}
	if next := waitForAgent(t, engine, chat.ID); next.Status != "idle" || requests.Load() != 2 {
		t.Fatalf("follow-up did not complete: %s, %d model requests", next.Error, requests.Load())
	}
	fileID := domain.DeliveredAttachmentPrefix + "example"
	file := domain.Attachment{ID: fileID, AgentID: chat.ID, Name: "result.txt", Size: 6}
	if err := engine.Store.SaveAttachment(file, []byte("result")); err != nil {
		t.Fatal(err)
	}
	var final domain.Message
	if err := engine.Store.Load("message", receipt.FinalID, &final); err != nil {
		t.Fatal(err)
	}
	final.Attachments = []domain.Attachment{file}
	if err := engine.Store.Save("message", final.ID, chat.ID, final); err != nil {
		t.Fatal(err)
	}
	reply, err := engine.buildShortChatEmailReply(t.Context(), config, receipt)
	if err != nil || reply.To != msg.From || reply.Text != "First reply" || len(reply.Files) != 1 || string(reply.Files[0].Data) != "result" {
		t.Fatalf("unexpected reply: %+v, %v", reply, err)
	}
	chats, err := engine.Store.ShortChats(owner, 100, 0, nil, nil)
	if err != nil || len(chats) != 1 {
		t.Fatalf("mail was accepted more than once: %v, %v", chats, err)
	}
}

func TestShortChatEmailKeepsWebAnswersPrivate(t *testing.T) {
	engine, _ := testEngine(t, nil)
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "mail-privacy"))
	id := shortChatEmailInputPrefix + "test"
	receipt := shortChatEmail{ID: id, Scope: "mailbox", ChatID: chat.ID, Status: "processing"}
	input := domain.AgentInput{ID: id, AgentID: chat.ID, Status: "active"}
	if err := engine.Store.SaveResources([]datastore.ResourceWrite{receipt.write(), agentInputWrite(chat.ID, input)}); err != nil {
		t.Fatal(err)
	}
	if err := engine.suppressShortChatEmail(chat.ID); err != nil {
		t.Fatal(err)
	}
	final := domain.Message{ID: NewID(), AgentID: chat.ID, Role: "assistant", Content: "Web-only information", CreatedAt: time.Now().UTC()}
	if err := engine.persistCodexCompletion(chat, final); err != nil {
		t.Fatal(err)
	}
	if err := engine.Store.Load(datastore.ShortChatEmailKind, id, &receipt); err != nil || receipt.Status != "discarded" || receipt.FinalID != "" {
		t.Fatalf("web answer could be emailed: %+v, %v", receipt, err)
	}
	if err := engine.Store.Load("agent_input", id, &input); err != nil || input.Status != "completed" {
		t.Fatalf("web turn completion was lost: %+v, %v", input, err)
	}
}
