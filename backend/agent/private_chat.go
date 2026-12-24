package agent

import (
	"archive/tar"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"path"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/ramdir"
	"github.com/lklehnert/zentrale/remote"
)

// A private chat is owned by a single authenticated socket. It has no durable
// agent, thread mapping, input queue, usage events, memory or recovery path.
type PrivateChat struct {
	engine                  *Engine
	ctx                     context.Context
	cancel                  context.CancelFunc
	stop                    func() bool
	releaseVPN              func()
	once                    sync.Once
	mu                      sync.Mutex
	owner                   string
	cfg                     privateChatConfig
	web                     webConfig
	client                  *codexproxy.Client
	preview                 privateDisplay
	thread                  string
	VMEnabled               bool
	ProviderKind            string
	Levels                  []string
	effort                  string
	git                     privateGit
	vm                      *remote.Connection
	machine                 domain.Machine
	cleanup                 func()
	scope, directory        string
	inputs                  map[string]PrivateFile
	inputBytes, outputBytes int
}

// The private display exists only during an active turn. The provider
// callback runs on another goroutine while the worker holds chat.mu.
type privateDisplay struct {
	mu         sync.Mutex
	thread, id string
	emit       func(PrivateUpdate)
}

func (d *privateDisplay) attach(thread string, emit func(PrivateUpdate)) func() {
	d.mu.Lock()
	d.thread, d.emit = thread, emit
	d.mu.Unlock()
	return func() {
		d.mu.Lock()
		defer d.mu.Unlock()
		d.thread, d.id, d.emit = "", "", nil
	}
}

func (d *privateDisplay) begin(thread string) (func(string), func()) {
	d.mu.Lock()
	defer d.mu.Unlock()
	if thread == "" || d.thread != thread || d.emit == nil || d.id != "" {
		return nil, nil
	}
	id := NewID()
	d.id = id
	remaining := 512 << 10
	return func(text string) {
			d.mu.Lock()
			defer d.mu.Unlock()
			if d.id == id && remaining > 0 {
				remaining -= len(text)
				if remaining >= 0 && text != "" {
					d.emit(PrivateUpdate{Type: "preview", ID: id, Text: text})
				}
			}
		}, func() {
			d.mu.Lock()
			defer d.mu.Unlock()
			if d.id == id {
				d.id = ""
				d.emit(PrivateUpdate{Type: "discard", ID: id})
			}
		}
}

type PrivateFile struct {
	Name     string `json:"name"`
	MimeType string `json:"mimeType,omitempty"`
	Data     []byte `json:"data"`
}

type PrivateUpdate struct {
	ID       string               `json:"id,omitempty"`
	Activity *domain.ToolActivity `json:"activity,omitempty"`
	More     bool                 `json:"more,omitempty"`
	Type     string               `json:"type"`
	Text     string               `json:"text,omitempty"`
	File     *PrivateFile         `json:"file,omitempty"`
}

func (engine *Engine) OpenPrivateChat(ctx context.Context, owner string) (*PrivateChat, error) {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if err := engine.ctx.Err(); err != nil {
		return nil, err
	}
	if err := ramdir.CheckSwap(); err != nil {
		return nil, err
	}
	cfg, err := engine.privateChatConfig()
	if err != nil {
		return nil, err
	}
	if cfg.Model.ModelID == "" {
		return nil, ErrPrivateModelMissing
	}
	web, err := cfg.web()
	if err != nil {
		return nil, err
	}
	execution, err := engine.ShortChatSettings()
	if err != nil {
		return nil, err
	}
	id := NewID()
	chat := &PrivateChat{engine: engine, owner: owner, cfg: cfg, web: web, VMEnabled: execution.enabled(), inputs: make(map[string]PrivateFile),
		scope: "shortchat-" + shortChatDigest(engine.installationID, id)[:56], directory: "chat-" + shortChatDigest(id, "workspace")}
	model, err := chat.authorize()
	if err != nil {
		return nil, err
	}
	var provider domain.Provider
	if err := engine.Store.LoadFields("provider", cfg.Model.ProviderID, &provider, []string{"kind"}); err != nil {
		return nil, err
	}
	chat.ProviderKind = provider.Kind
	chat.effort = cfg.Model.ReasoningLevel
	chat.Levels = model.ReasoningLevels
	if len(chat.Levels) == 0 {
		chat.Levels = domain.ReasoningLevels(provider.Kind, cfg.Model.ModelID)
	}
	chat.releaseVPN, err = engine.protect()
	if err != nil {
		return nil, err
	}
	select {
	case engine.sideSlots <- struct{}{}:
	default:
		chat.releaseVPN()
		return nil, errors.New("no private chat slots available")
	}
	chat.ctx, chat.cancel = context.WithCancel(ctx)
	engine.workers.Add(1)
	chat.stop = context.AfterFunc(engine.ctx, chat.cancel)
	context.AfterFunc(chat.ctx, chat.Close)
	return chat, nil
}

var ErrPrivateModelMissing = errors.New("no private chat model configured")

func (chat *PrivateChat) authorize() (domain.LanguageModel, error) {
	account, err := chat.engine.usageAccount(domain.Agent{ChatOwnerID: chat.owner})
	if err != nil {
		return domain.LanguageModel{}, err
	}
	if account.MonthlyTokenLimit > 0 || account.MonthlyCostLimit > 0 {
		return domain.LanguageModel{}, errOpaqueUsage
	}
	if err := chat.engine.requireProviderScope(chat.cfg.Model.ProviderID, ""); err != nil {
		return domain.LanguageModel{}, err
	}
	return chat.engine.validateModelChoice(chat.cfg.Model)
}

// The socket owns this override. Leave the persisted model and the config
// snapshot used to detect administrator changes untouched.
func (chat *PrivateChat) SetEffort(level string) bool {
	chat.mu.Lock()
	defer chat.mu.Unlock()
	if chat.ctx.Err() != nil || level == "" {
		return false
	}
	if len(chat.Levels) > 0 {
		if !slices.Contains(chat.Levels, level) {
			return false
		}
	} else if level != "default" && !domain.ReasoningLevel(level) {
		return false
	}
	chat.effort = level
	return true
}

func (chat *PrivateChat) Settings() PrivateChatSettings { return chat.cfg.PrivateChatSettings }
func (chat *PrivateChat) Done() <-chan struct{}         { return chat.ctx.Done() }
func (chat *PrivateChat) Close() {
	chat.once.Do(func() {
		chat.cancel()
		chat.stop()
		chat.mu.Lock()
		defer chat.mu.Unlock()
		if chat.client != nil {
			chat.client.Close()
			chat.client = nil
		}
		if chat.vm != nil {
			ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
			_ = remote.StopShortChatVM(ctx, chat.vm, chat.machine, chat.scope)
			cancel()
			chat.cleanup()
			chat.vm = nil
		}
		clear(chat.inputs)
		chat.git = privateGit{}
		chat.releaseVPN()
		<-chat.engine.sideSlots
		chat.engine.workers.Done()
	})
}

func (chat *PrivateChat) tools() []providers.Tool {
	var tools []providers.Tool
	if chat.web.Provider != "off" {
		tools = webTools(false, false)
	}
	if chat.VMEnabled {
		tools = append(tools, shortChatShellTools()...)
		// Codex fixes dynamic tools at thread start. A source may be added
		// between turns. Every request still requires a current socket grant.
		tools = append(tools, conversationGitTool())
	}
	return tools
}

func (chat *PrivateChat) start(ctx context.Context, model domain.LanguageModel) error {
	provider, err := chat.engine.providerWithCredentials(ctx, chat.cfg.Model.ProviderID)
	if err != nil {
		return err
	}
	client, err := codexproxy.StartSession(chat.ctx, codexproxy.Session{Temporary: true, Side: true, Provider: provider, Model: model, PrivatePreview: chat.preview.begin})
	if err != nil {
		return err
	}
	settings := map[string]any{"ephemeral": true, "approvalPolicy": "never", "sandbox": "read-only", "environments": codexproxy.VMEnvironments("")}
	configureSession(settings, chat.tools(), true, false, chat.web.Provider != "off", true)
	var reply struct{ Thread struct{ ID string } }
	err = client.Call(ctx, "thread/start", settings, &reply)
	if err != nil || reply.Thread.ID == "" {
		client.Close()
		return errors.New("private thread unavailable")
	}
	chat.client, chat.thread = client, reply.Thread.ID
	return nil
}

// Both the initial question and every steering input pass the same access,
// model, attachment and configuration checks. Only the RPC worker touches
// the temporary workspace and the file map.
func (chat *PrivateChat) prepare(input privateInput) (domain.LanguageModel, string, error) {
	text, file := input.text, input.file
	if err := chat.ctx.Err(); err != nil {
		return domain.LanguageModel{}, "", err
	}
	model, err := chat.authorize()
	if err != nil {
		return domain.LanguageModel{}, "", err
	}
	current, err := chat.engine.privateChatConfig()
	if err != nil || current != chat.cfg {
		return domain.LanguageModel{}, "", errors.New("private configuration changed, reopen the chat")
	}
	if len(chat.git.sources) != 0 {
		text += "\nConfigured Git sources (data): " + JSON(chat.git.sources)
	}
	if file != nil {
		if ready, ok := chat.inputs[input.token]; ok {
			return model, text + privateFileNote(ready.Name, input.token), nil
		}
		name, err := attachmentFilename(file.Name)
		if err != nil || !chat.VMEnabled || len(chat.inputs) >= 32 || int64(len(file.Data)+chat.inputBytes) > int64(MaxAttachmentBytes) {
			return domain.LanguageModel{}, "", errors.New("invalid private file")
		}
		id := input.token
		chat.inputs[id] = PrivateFile{Name: name, Data: file.Data}
		chat.inputBytes += len(file.Data)
		text += privateFileNote(name, id)
	}
	return model, text, nil
}

func privateFileNote(name, id string) string {
	return "\n[Private file for run_code: " + name + ", attachment ID: " + id + "]"
}

func (chat *PrivateChat) run(ctx context.Context, input privateInput, inbox *PrivateInbox, emit func(PrivateUpdate)) (string, error) {
	chat.mu.Lock()
	defer chat.mu.Unlock()
	latest := input
	resume := false
	attempt := 0
	for {
		if err := ctx.Err(); err != nil {
			return "", err
		}
		model, text, err := chat.prepare(input)
		if err != nil {
			return "", err
		}
		if chat.client == nil {
			err = chat.start(ctx, model)
		}
		if err == nil {
			if !resume {
				emit(PrivateUpdate{Type: "accepted", ID: input.id})
			}
			var answer string
			chat.client.Steering = inbox.steering(chat, emit, &latest)
			answer, err = chat.attempt(ctx, text, emit)
			chat.client.Steering = nil
			if err == nil {
				return answer, nil
			}
			// A live thread has already admitted this prompt. Continue on
			// that thread, never replay the prompt, attachment or tool call.
			resume = true
			input = latest
			input.text = continuationInstruction + continuationContext(latest.text)
		}
		delay := planInputs(nil, true, false, attempt).delay
		if delay == 0 || requiresIntervention(err) || ctx.Err() != nil || chat.ctx.Err() != nil {
			return "", err
		}
		attempt++
		emit(PrivateUpdate{Type: "retry"})
		var wake <-chan struct{}
		if resume {
			wake = inbox.wake
		}
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case <-chat.ctx.Done():
			return "", chat.ctx.Err()
		case <-chat.engine.retryWait(delay):
		case <-wake:
			// As for a persistent turn, a new direction takes priority.
			if next, ok := inbox.next(); ok {
				inbox.remove()
				input, latest, resume, attempt = next, next, false, 0
			}
		}
		emit(PrivateUpdate{Type: "resuming"})
	}
}

func (chat *PrivateChat) attempt(ctx context.Context, text string, emit func(PrivateUpdate)) (string, error) {
	params := map[string]any{"input": []map[string]string{{"type": "text", "text": text}}, "sandboxPolicy": map[string]any{"type": "readOnly", "networkAccess": false}}
	setTurnEffort(params, chat.effort)
	var answer string
	var streamed int
	if chat.ProviderKind == "redpill" {
		detach := chat.preview.attach(chat.thread, emit)
		defer detach()
	}
	var toolBytes int
	reusable, err := chat.client.InterruptibleTurn(ctx, chat.ctx, chat.thread, params, func(ctx context.Context, msg codexproxy.Message) error {
		var event struct {
			ThreadID, ItemID, Delta, Tool, Namespace string
			Arguments                                map[string]any
			Item                                     struct{ ID, Type, Text string }
		}
		if json.Unmarshal(msg.Params, &event) != nil || event.ThreadID != chat.thread {
			return chat.client.Reject(msg)
		}
		switch msg.Method {
		case "item/agentMessage/delta":
			streamed += len(event.Delta)
			if streamed > 512<<10 {
				return errors.New("private response too long")
			}
			emit(PrivateUpdate{Type: "delta", ID: event.ItemID, Text: event.Delta})
		case "item/completed":
			if event.Item.Type == "agentMessage" {
				answer = event.Item.Text
				if len(answer) > 512<<10 {
					return errors.New("private response too long")
				}
				emit(PrivateUpdate{Type: "message", ID: event.Item.ID, Text: answer})
			}
		case "item/tool/call":
			if event.Namespace != "" || len(msg.ID) == 0 || !slices.ContainsFunc(chat.tools(), func(t providers.Tool) bool { return t.Name == event.Tool }) {
				return chat.client.Reject(msg)
			}
			output, ok := chat.callTool(ctx, event.Tool, event.Arguments, &toolBytes, emit)
			return chat.client.Reply(msg.ID, map[string]any{"success": ok, "contentItems": []map[string]string{{"type": "inputText", "text": output}}})
		default:
			return chat.client.Reject(msg)
		}
		return nil
	})
	if !reusable {
		chat.cancel()
	}
	if err == nil && (answer == "" || len(answer) > 512<<10) {
		err = errors.New("invalid private response")
	}
	return answer, err
}

// Tool activity travels only on the owning socket. Keep large files on
// the file channel, bound diagnostic payloads and never expose raw errors.
func (chat *PrivateChat) callTool(ctx context.Context, name string, args map[string]any, used *int, emit func(PrivateUpdate)) (string, bool) {
	const unavailable = "Tool unavailable or failed. Do not retry using another service."
	const omitted = `{"result":"…"}`
	bounded := func(value string) string {
		if len(value) > 128<<10 || *used+len(value) > 512<<10 {
			return omitted
		}
		*used += len(value)
		return value
	}
	id := NewID()
	arguments := bounded(JSON(args))
	update := func(content string) {
		emit(PrivateUpdate{Type: "tool", ID: id, Activity: &domain.ToolActivity{Name: name, Arguments: arguments, Content: content, Network: name == "web_search" || name == "web_read" || name == agentGitToolName}})
	}
	update(`{"status":"running"}`)
	result, err := chat.tool(ctx, name, args, emit)
	if err != nil {
		update(`{"error":"Fehlgeschlagen"}`)
		return unavailable, false
	}
	output := JSON(result)
	update(bounded(`{"result":` + output + "}"))
	return output, true
}

func (chat *PrivateChat) tool(ctx context.Context, name string, args map[string]any, emit func(PrivateUpdate)) (any, error) {
	if (name == "web_search" || name == "web_read") && (chat.web.Provider == "parallel" || chat.web.Provider == "tinfoil") {
		return chat.web.call(ctx, name, args)
	}
	if !chat.VMEnabled {
		return nil, errors.New("tool disabled")
	}
	settings, err := chat.engine.ShortChatSettings()
	if err != nil || !settings.enabled() {
		return nil, errors.New("execution disabled")
	}
	ensureVM := func() error {
		if chat.vm == nil {
			chat.vm, chat.machine, chat.cleanup, err = remote.DisposableShortChatConnection(chat.engine.installationID)
		}
		return err
	}
	switch name {
	case agentGitToolName:
		if !allowsGit(chat.git.sources, stringArg(args, "repository"), stringArg(args, "operation") == "push") {
			return nil, errGitDenied
		}
		if err := ensureVM(); err != nil {
			return nil, err
		}
		return runGit(ctx, chatTunnel(chat.vm, chat.machine, chat.scope, chat.directory), args, chat.git.access)
	case shortChatShellTool:
		command := stringArg(args, "command")
		if strings.TrimSpace(command) == "" || len(command) > 32768 || strings.ContainsRune(command, 0) {
			return nil, errors.New("invalid script")
		}
		attachments, err := chat.attachments(args["attachmentIds"])
		if err != nil {
			return nil, err
		}
		if err := ensureVM(); err != nil {
			return nil, err
		}
		ctx, cancel := context.WithTimeout(ctx, 5*time.Minute)
		defer cancel()
		return remote.RunShortChatShell(ctx, chat.vm, chat.machine, chat.scope, chat.directory, command, attachments)
	case domain.DeliverFileTool:
		if chat.vm == nil {
			return nil, errShortChatFileNotFound
		}
		workspace, err := remote.ShortChatWorkspacePath(chat.vm, chat.scope)
		if err != nil {
			return nil, err
		}
		filename, err := shortChatDeliveryPath(stringArg(args, "path"))
		if err != nil {
			return nil, err
		}
		err = streamLocalChatFile(workspace, path.Join(chat.directory, filename), func(size int64, r io.Reader) error {
			if int64(chat.outputBytes)+size > MaxAttachmentBytes {
				return ErrWorkspaceFileTooLarge
			}
			data, err := io.ReadAll(r)
			if err != nil {
				return err
			}
			chat.outputBytes += len(data)
			emit(PrivateUpdate{Type: "file", File: &PrivateFile{Name: path.Base(filename), MimeType: http.DetectContentType(data), Data: data}})
			return nil
		})
		return "Delivered", err
	}
	return nil, errors.New("unknown private tool")
}

func (chat *PrivateChat) attachments(value any) (io.Reader, error) {
	if value == nil {
		return nil, nil
	}
	ids, ok := value.([]any)
	if !ok || len(ids) > len(chat.inputs) {
		return nil, errors.New("invalid attachments")
	}
	if len(ids) == 0 {
		return nil, nil
	}
	var data bytes.Buffer
	writer := tar.NewWriter(&data)
	seen := map[string]bool{}
	for _, item := range ids {
		id, _ := item.(string)
		file, ok := chat.inputs[id]
		if !ok || seen[id] {
			return nil, errors.New("unknown attachment")
		}
		seen[id] = true
		if err := writer.WriteHeader(&tar.Header{Name: id + "/" + file.Name, Size: int64(len(file.Data)), Mode: 0600}); err != nil {
			return nil, err
		}
		if _, err := writer.Write(file.Data); err != nil {
			return nil, err
		}
	}
	return &data, writer.Close()
}
