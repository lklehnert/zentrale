package agent

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"log/slog"
	"net/textproto"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/datastore"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/mailbox"
)

const shortChatEmailInputPrefix = "mail-input-"
const shortChatEmailPollInterval = 20 * time.Second
const shortChatEmailWindow = 72 * time.Hour

var errMailboxChanged = errors.New("mailbox configuration changed")

type shortChatEmail struct {
	ID, Scope, ChatID, OwnerID, From, Subject, MessageID string
	AuthService, FinalID                                 string
	Status                                               string `json:"status"`
	CreatedAt, NextAttempt                               time.Time
	Attempts                                             int
}

func (engine *Engine) superviseShortChatEmail() {
	ticker := time.NewTicker(shortChatEmailPollInterval)
	defer ticker.Stop()
	for engine.ctx.Err() == nil {
		config, err := engine.shortChatEmailConfig()
		if err == nil && config.Enabled {
			err = engine.pollShortChatEmail(config)
		}
		if err != nil && engine.ctx.Err() == nil && !errors.Is(err, errMailboxChanged) {
			slog.Warn("short-chat mailbox poll failed", "error", err)
		}
		var poll <-chan time.Time
		if config.Enabled || err != nil {
			poll = ticker.C
		}
		select {
		case <-engine.ctx.Done():
			return
		case <-poll:
		case <-engine.shortChatEmailWake:
		}
	}
}

func (engine *Engine) pollShortChatEmail(config shortChatEmailConfig) error {
	ctx, cancel := context.WithTimeout(engine.ctx, 60*time.Second)
	defer cancel()
	seen, pending, err := engine.Store.ShortChatEmailReceipts(ctx, config.scope())
	if err != nil {
		return err
	}
	sends := 0
	for _, data := range pending {
		var receipt shortChatEmail
		if err := json.Unmarshal(data, &receipt); err != nil {
			return err
		}
		attempted, err := engine.processShortChatEmail(ctx, config, receipt)
		if err != nil {
			return err
		}
		if attempted {
			sends++
			if sends >= 4 {
				break
			}
		}
	}
	if len(pending) >= 16 || ctx.Err() != nil {
		return nil
	}
	reads := 0
	return mailbox.Scan(ctx, config.transport(), func(key string, read func() ([]byte, error)) (bool, error) {
		id := shortChatEmailInputPrefix + shortChatEmailDigest(config.scope(), key)
		if seen[id] {
			return true, nil
		}
		seen[id] = true
		reads++
		raw, err := read()
		if err == nil {
			var msg mailbox.Message
			msg, err = mailbox.Parse(raw, config.AuthService, func(from string) bool { return config.usernameFor(from) != "" })
			if err == nil {
				err = engine.acceptShortChatEmail(config, id, msg)
			}
		}
		if errors.Is(err, mailbox.ErrDiscard) {
			if err := engine.checkShortChatMailbox(config); err != nil {
				return false, err
			}
			_, err = engine.Store.AcceptShortChatEmail(datastore.ResourceWrite{
				ID: id, Parent: config.scope(), Value: map[string]string{"status": "discarded"},
			}, nil, nil)
		}
		return reads < min(8, 16-len(pending)), err
	})
}

func (engine *Engine) acceptShortChatEmail(config shortChatEmailConfig, id string, msg mailbox.Message) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if err := engine.ctx.Err(); err != nil {
		return err
	}
	if err := engine.checkShortChatMailbox(config); err != nil {
		return err
	}
	owner, err := engine.Store.AccountByUsername(config.usernameFor(msg.From))
	if errors.Is(err, sql.ErrNoRows) || owner.Disabled {
		return mailbox.ErrDiscard
	}
	if err != nil {
		return err
	}
	chat := newShortChat(owner.ID, defaultShortChatName, false, domain.ModelChoice{})
	receipt := shortChatEmail{
		ID: id, Scope: config.scope(), ChatID: chat.ID, OwnerID: owner.ID,
		From: msg.From, Subject: msg.Subject, MessageID: msg.ID, AuthService: config.AuthService,
		Status: "processing", CreatedAt: time.Now().UTC(),
	}
	input := domain.AgentInput{ID: id, AgentID: chat.ID, Text: msg.Text, Mode: "queue", Status: "queued", CreatedAt: receipt.CreatedAt}
	files := make([]datastore.EmailAttachment, 0, len(msg.Files))
	for _, file := range msg.Files {
		attachment := storedAttachment(chat, NewID(), file.Name, file.Data)
		input.Attachments = append(input.Attachments, attachment)
		input.AttachmentIDs = append(input.AttachmentIDs, attachment.ID)
		files = append(files, datastore.EmailAttachment{Metadata: attachment, Bytes: file.Data})
	}
	accepted, err := engine.Store.AcceptShortChatEmail(receipt.write(), []datastore.ResourceWrite{
		{Kind: "agent", ID: chat.ID, Value: chat},
		agentInputWrite(chat.ID, input),
	}, files)
	if err != nil || !accepted {
		return err
	}
	engine.Emit("agent", chat.ID, chat)
	engine.wakeAcceptedInput(chat, input)
	return nil
}

func (engine *Engine) checkShortChatMailbox(config shortChatEmailConfig) error {
	current, err := engine.shortChatEmailConfig()
	if err != nil {
		return err
	}
	if !current.Enabled || current.Revision != config.Revision {
		return errMailboxChanged
	}
	return nil
}

func (receipt shortChatEmail) write() datastore.ResourceWrite {
	return datastore.ResourceWrite{Kind: datastore.ShortChatEmailKind, ID: receipt.ID, Parent: receipt.Scope, Value: receipt}
}

func shortChatEmailInput(input domain.AgentInput) bool {
	return strings.HasPrefix(input.ID, shortChatEmailInputPrefix)
}

// A web question or approval can enrich the model's context with information
// the user only supplied inside Zentrale. Keep that whole turn in the chat.
func (engine *Engine) suppressShortChatEmail(chatID string) error {
	inputs, err := engine.Store.AgentInputs(chatID)
	if err != nil {
		return err
	}
	for _, input := range inputs {
		if input.Status == "active" && shortChatEmailInput(input) {
			_, err := engine.Store.UpdateShortChatEmail(input.ID, "processing", map[string]string{"status": "discarded"})
			return err
		}
	}
	return nil
}

// The outbound reply is linked to the exact final message in the same commit
// that completes its input. Steering from the web can introduce private context
// into that turn, so only a turn with the mail input alone is eligible.
func (engine *Engine) shortChatEmailAnswer(inputs []domain.AgentInput, message domain.Message) (*datastore.ResourceWrite, error) {
	var inputID string
	active := 0
	for _, input := range inputs {
		if input.Status == "active" && !input.Continuation {
			active++
			if shortChatEmailInput(input) {
				inputID = input.ID
			}
		}
	}
	if inputID == "" {
		return nil, nil
	}
	var receipt shortChatEmail
	if err := engine.Store.Load(datastore.ShortChatEmailKind, inputID, &receipt); errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	} else if err != nil {
		return nil, err
	}
	if receipt.Status != "processing" || receipt.ChatID != message.AgentID {
		return nil, nil
	}
	if active == 1 {
		receipt.Status, receipt.FinalID = "ready", message.ID
	} else {
		receipt.Status = "discarded"
	}
	write := receipt.write()
	return &write, nil
}

func (engine *Engine) processShortChatEmail(ctx context.Context, config shortChatEmailConfig, receipt shortChatEmail) (bool, error) {
	now := time.Now().UTC()
	if receipt.Status == "sending" {
		if now.Before(receipt.NextAttempt) {
			return false, nil
		}
		return false, engine.finishShortChatEmail(receipt, "uncertain")
	}
	if now.Sub(receipt.CreatedAt) > shortChatEmailWindow || !strings.EqualFold(config.AuthService, receipt.AuthService) {
		return false, engine.finishShortChatEmail(receipt, "discarded")
	}
	owner, err := engine.Store.AccountByUsername(config.usernameFor(receipt.From))
	if errors.Is(err, sql.ErrNoRows) || err == nil && (owner.Disabled || owner.ID != receipt.OwnerID) {
		return false, engine.finishShortChatEmail(receipt, "discarded")
	}
	if err != nil {
		return false, err
	}
	var chat domain.Agent
	if err := engine.Store.Load("agent", receipt.ChatID, &chat); errors.Is(err, sql.ErrNoRows) {
		return false, engine.finishShortChatEmail(receipt, "discarded")
	} else if err != nil {
		return false, err
	}
	if chat.ChatOwnerID != owner.ID || chat.ProjectID != "" || chat.Role != "main" || chat.ParentID != "" {
		return false, engine.finishShortChatEmail(receipt, "discarded")
	}
	if receipt.Status == "processing" {
		var input domain.AgentInput
		if err := engine.Store.Load("agent_input", receipt.ID, &input); err != nil {
			if errors.Is(err, sql.ErrNoRows) {
				return false, engine.finishShortChatEmail(receipt, "discarded")
			}
			return false, err
		}
		switch input.Status {
		case "paused", "completed":
			return false, engine.finishShortChatEmail(receipt, "discarded")
		case "cancelled":
			if input.DeliveredAt.IsZero() || chat.Status == "idle" || chat.Status == "stopped" {
				return false, engine.finishShortChatEmail(receipt, "discarded")
			}
			if chat.Status != "error" {
				return false, nil
			}
		case "blocked":
			// The turn failed before it produced a final answer. Send only a
			// generic outcome. Provider diagnostics can contain private data.
		default:
			if chat.Status != "error" && chat.Status != "stopped" && engine.RunState(chat.ID).Phase != "error" {
				return false, nil
			}
		}
	}
	if now.Before(receipt.NextAttempt) {
		return false, nil
	}
	reply, err := engine.buildShortChatEmailReply(ctx, config, receipt)
	if errors.Is(err, mailbox.ErrDiscard) {
		return false, engine.finishShortChatEmail(receipt, "discarded")
	}
	if err != nil {
		return false, err
	}
	if err := engine.checkShortChatMailbox(config); err != nil {
		return false, err
	}
	previous := receipt.Status
	receipt.Status, receipt.NextAttempt = "sending", now.Add(2*time.Minute)
	receipt.Attempts++
	claimed, err := engine.Store.UpdateShortChatEmail(receipt.ID, previous, receipt)
	if err != nil || !claimed {
		return false, err
	}
	err = mailbox.Send(ctx, config.transport(), reply)
	var smtpError *textproto.Error
	switch {
	case err == nil:
		return true, engine.finishShortChatEmail(receipt, "sent")
	case errors.Is(err, mailbox.ErrDeliveryUncertain):
		return true, engine.finishShortChatEmail(receipt, "uncertain")
	case receipt.Attempts >= 5 || errors.As(err, &smtpError) && smtpError.Code >= 500:
		return true, engine.finishShortChatEmail(receipt, "failed")
	default:
		receipt.Status, receipt.NextAttempt = previous, now.Add(time.Minute<<uint(receipt.Attempts-1))
		_, err := engine.Store.UpdateShortChatEmail(receipt.ID, "sending", receipt)
		return true, err
	}
}

func (engine *Engine) finishShortChatEmail(receipt shortChatEmail, outcome string) error {
	// After delivery or discard, retain only the transport deduplication key.
	changed, err := engine.Store.UpdateShortChatEmail(receipt.ID, receipt.Status, map[string]string{"status": outcome})
	if changed && (outcome == "failed" || outcome == "uncertain") {
		slog.Warn("short-chat reply delivery ended", "status", outcome, "chat", receipt.ChatID)
	}
	return err
}

func (engine *Engine) buildShortChatEmailReply(ctx context.Context, config shortChatEmailConfig, receipt shortChatEmail) (mailbox.Reply, error) {
	_, senderDomain, _ := mailbox.Address(config.From)
	subject := "Re: " + receipt.Subject
	if receipt.Subject == "" {
		subject = "Zentrale"
	} else if strings.HasPrefix(strings.ToLower(receipt.Subject), "re:") {
		subject = receipt.Subject
	}
	reply := mailbox.Reply{To: receipt.From, Subject: subject, ID: "<" + receipt.ID + "@" + senderDomain + ">",
		InReplyTo: receipt.MessageID, Date: time.Now().UTC(), Text: "The short chat could not complete this request."}
	if receipt.FinalID == "" {
		return reply, nil
	}
	messages, err := engine.Store.MessageHistory(ctx, receipt.ChatID)
	if err != nil {
		return reply, err
	}
	var active, found bool
	var attachments []domain.Attachment
	for _, message := range messages {
		if message.ID == receipt.ID && message.Role == "user" {
			active = true
			continue
		}
		if !active {
			continue
		}
		if message.Role == "user" {
			// A later edit or turn must not be sent to the original recipient.
			break
		}
		if message.Role == "tool" || message.ID == receipt.FinalID {
			attachments = append(attachments, message.Attachments...)
		}
		if message.ID == receipt.FinalID && message.Role == "assistant" {
			reply.Text, found = strings.TrimSpace(message.Content), true
			break
		}
	}
	if !found {
		return reply, mailbox.ErrDiscard
	}
	if reply.Text == "" {
		reply.Text = "The short chat completed."
	}
	seen := make(map[string]bool)
	var total int64
	var omitted bool
	for _, attachment := range attachments {
		if attachment.AgentID != receipt.ChatID || !strings.HasPrefix(attachment.ID, domain.DeliveredAttachmentPrefix) || seen[attachment.ID] {
			continue
		}
		seen[attachment.ID] = true
		link := attachment.Delivery().DownloadURL
		reply.Text = strings.ReplaceAll(reply.Text, "]("+link+")", "]")
		reply.Text = strings.ReplaceAll(reply.Text, link, attachment.Name)
		if attachment.Size > mailbox.MaxFileBytes-total {
			omitted = true
			continue
		}
		metadata, data, err := engine.Store.Attachment(receipt.ChatID, attachment.ID)
		if errors.Is(err, sql.ErrNoRows) {
			omitted = true
			continue
		}
		if err != nil {
			return reply, err
		}
		total += int64(len(data))
		reply.Files = append(reply.Files, mailbox.File{Name: metadata.Name, Data: data})
	}
	if len(reply.Text) > 8000 {
		reply.Text = strings.ToValidUTF8(reply.Text[:8000], "") + "…"
	}
	if omitted {
		reply.Text += "\n\nSome files are available in the short chat."
	}
	return reply, nil
}
