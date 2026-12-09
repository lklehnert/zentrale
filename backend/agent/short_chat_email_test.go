package agent

import (
	"context"
	"strings"
	"testing"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/mailbox"
	"github.com/lklehnert/zentrale/providers"
)

func TestShortChatEmailUsesPrivateChatAndExactFinalTurn(t *testing.T) {
	provider := providerFunction(func(_ context.Context, request providers.Request) (providers.Result, error) {
		if len(request.Messages) == 1 {
			if !strings.Contains(request.System, "Keep the final answer concise") || strings.Contains(request.System, "mail@example.org") {
				t.Error("the incoming turn is missing its format hint or discloses its transport")
			}
			if len(request.Messages[0].Attachments) != 1 {
				t.Error("incoming attachment was not included in the turn")
			}
			return providers.Result{Text: "First reply", UsageKnown: true}, nil
		}
		return providers.Result{Text: "Private follow-up", UsageKnown: true}, nil
	})
	engine, _ := testEngine(t, provider)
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
	waitForAgent(t, engine, chat.ID)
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
