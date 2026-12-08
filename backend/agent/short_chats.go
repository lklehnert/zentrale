package agent

import (
	"context"
	"errors"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/fileshare"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/remote"
)

const maxChatTextBytes = 64 << 10
const defaultShortChatName = "New chat"

func (engine *Engine) CreateShortChat(ownerID, name string) (domain.Agent, error) {
	return engine.CreateShortChatWithModel(ownerID, name, domain.ModelChoice{})
}

func (engine *Engine) CreateShortChatWithModel(ownerID, name string, choice domain.ModelChoice) (domain.Agent, error) {
	owner, err := engine.Store.UserAccount(ownerID)
	if err != nil || owner.Disabled {
		return domain.Agent{}, errors.New("chat owner is not active")
	}

	name = strings.TrimSpace(name)
	explicitName := name != ""
	if !explicitName {
		name = defaultShortChatName
	}
	if len(name) > 256 {
		return domain.Agent{}, errors.New("chat name exceeds 256 bytes")
	}

	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	if choice != (domain.ModelChoice{}) {
		if choice.ModelID == "" || choice.ProviderID == "" {
			return domain.Agent{}, errors.New("select a model")
		}

		choice, err = engine.resolveScopedChoice(ChatModels, owner.ID, choice, "main")
		if err != nil {
			return domain.Agent{}, err
		}
	}

	chat := domain.Agent{
		ID: NewID(), ChatOwnerID: owner.ID, Name: name, ChatNamed: explicitName,
		Role: "main", Status: "idle",
		ModelID: choice.ModelID, ProviderID: choice.ProviderID, ReasoningLevel: choice.ReasoningLevel,
	}
	return chat, engine.saveAgent(chat)
}

// SetShortChatPinned only mutates the standalone chat belonging to this user.
// It is valid even while the chat is responding; input delivery and pinning
// share configMu so a first-message title update cannot overwrite the pin.
func (engine *Engine) SetShortChatPinned(ownerID, id string, pinned bool) error {
	engine.configMu.Lock()
	defer engine.configMu.Unlock()

	var chat domain.Agent
	if err := engine.Store.Load("agent", id, &chat); err != nil || ownerID == "" ||
		chat.ChatOwnerID != ownerID || chat.ProjectID != "" || chat.ParentID != "" || chat.Role != "main" {
		return errors.New("chat is unavailable")
	}
	if chat.ChatPinned == pinned {
		return nil
	}

	fields := map[string]any{"chatPinned": pinned}
	if !pinned {
		fields["chatUnpinnedAt"] = time.Now().UTC().Format(time.RFC3339Nano)
	}
	return engine.patchAgent(id, fields)
}

func (engine *Engine) shortChatTools(chatID string) []providers.Tool {
	tools := []providers.Tool{{
		Name:        "attachment_read",
		Description: "Read a UTF-8 text attachment from this chat by ID (up to 64 KiB).",
		Schema:      objectSchema(map[string]any{"id": textProperty("Attachment ID from message metadata")}, "id"),
	}}
	tools = append(tools,
		providers.Tool{Name: "web_search", Description: "Search the public web for current information without starting the code environment.",
			Schema: objectSchema(map[string]any{
				"query": textProperty(publicSearchQueryHelp),
				"exact": map[string]any{"type": "boolean", "description": publicSearchExactHelp},
			}, "query")},
		providers.Tool{Name: "web_read", Description: "Read text and links from a public web page without starting the code environment.",
			Schema: objectSchema(map[string]any{"url": textProperty("Public HTTP(S) URL")}, "url")},
	)
	if engine.Store.HasShortChatDocuments(context.Background()) {
		tools = append(tools, providers.Tool{
			Name: "knowledge_search", Description: "Search the administrator-curated manuals and references shared with short chats. Returns relevant excerpts, document IDs, section numbers and PDF pages. Use focused keywords.",
			Schema: objectSchema(map[string]any{"query": textProperty("Search keywords in the document language")}, "query"),
		}, providers.Tool{
			Name: "knowledge_read", Description: "Read a numbered section of a reference found by knowledge_search. Use a nearby section number for additional context.",
			Schema: objectSchema(map[string]any{
				"documentId": textProperty("Document ID from knowledge_search"),
				"section":    integerProperty(1, 30000),
			}, "documentId", "section"),
		})
	}
	shares, _ := engine.chatFileShares(chatID)
	if len(shares) > 0 {
		tools = append(tools, providers.Tool{
			Name: "share_list", Description: "Discover this chat owner's private file shares when looking for existing internal documents, templates or source data, even if the user did not name a share. Returns names, protocols and IDs for the other share tools.",
			Schema: objectSchema(map[string]any{}),
		})
		tools = append(tools, providers.Tool{
			Name:        "share_directory",
			Description: "List files and folders with directly usable share-relative paths. Use an empty path for the share root.",
			Schema: objectSchema(map[string]any{
				"shareId": textProperty("File share ID from share_list"),
				"path":    textProperty("Path relative to the share root"),
			}, "shareId", "path"),
		}, providers.Tool{
			Name:        "share_read",
			Description: "Read a UTF-8 excerpt from a plain text file or an indexed textPath. Default: first 4096 bytes. Continue using nextOffset.",
			Schema: objectSchema(map[string]any{
				"shareId": textProperty("File share ID from share_list"),
				"path":    textProperty("Share-relative path, or the textPath from a DomainShare search result"),
				"offset":  integerProperty(0, fileshare.MaxReadBytes),
				"limit":   integerProperty(1, maxShareExcerptBytes),
			}, "shareId", "path"),
		})
		var indexed []string
		for _, share := range shares {
			if share.Protocol == fileshare.ProtocolDomainShare {
				indexed = append(indexed, share.ID)
			}
		}
		if len(indexed) > 0 {
			shareIDHelp := "DomainShare ID from share_list"
			if len(indexed) == 1 {
				shareIDHelp = "Use " + indexed[0] + " for the available indexed share"
			}
			tools = append(tools, providers.Tool{
				Name: "share_search", Description: "Search private DomainShare documents by filename and content. Returns paths to originals and textPath when the format supports indexed text.",
				Schema: objectSchema(map[string]any{
					"shareId": textProperty(shareIDHelp),
					"query":   textProperty("Search terms"),
					"cursor":  textProperty("Optional nextCursor from a previous search with the same query"),
				}, "shareId", "query"),
			})
		}
	}
	if settings, err := engine.ShortChatSettings(); err == nil && settings.enabled() {
		tools = append(tools, providers.Tool{
			Name:        domain.DeliverFileTool,
			Description: "Retrieve a requested existing file from the former short-chat workspace and attach it to the conversation. Accepts one regular file up to 25 MiB.",
			Schema:      objectSchema(map[string]any{"path": textProperty("File path relative to this chat's code workspace")}, "path"),
		})
	}
	return engine.withHumanizerTool(tools)
}

// A forged tool call cannot select the project dispatcher, even if the
// provider returns a tool we did not advertise.
func (engine *Engine) shortChatTool(ctx context.Context, chat domain.Agent, call providers.Call) (any, error) {
	if err := engine.activeChatOwner(chat); err != nil {
		return nil, err
	}

	reportPhase := func(phase string) {
		if ctx.Err() == nil {
			engine.setRunState(chat.ID, phase, nil)
		}
	}
	defer reportPhase("tools")
	ctx = remote.WithStartupProgress(ctx, reportPhase)
	shareID, path := stringArg(call.Arguments, "shareId"), stringArg(call.Arguments, "path")
	switch call.Name {
	case shortChatMemoryToolName:
		return engine.learnShortChatMemory(ctx, chat, call.Arguments)
	case "knowledge_search":
		reportPhase("searching_knowledge")
		return engine.Store.SearchShortChatDocuments(ctx, stringArg(call.Arguments, "query"))
	case "knowledge_read":
		reportPhase("reading_file")
		section, valid := excerptArgument(call.Arguments, "section", 0, 1, 30000)
		if !valid || section == 0 {
			return nil, errors.New("select a valid reference section")
		}
		return engine.Store.ShortChatPassage(ctx, stringArg(call.Arguments, "documentId"), int(section))
	case "web_search":
		reportPhase("web_search")
		return searchPublicWeb(ctx, chatWebClient, stringArg(call.Arguments, "query"), boolArg(call.Arguments, "exact"))
	case "web_read":
		reportPhase("web_read")
		return fetchChatWeb(ctx, stringArg(call.Arguments, "url"))
	case "share_list":
		reportPhase("reading_shares")
		return engine.chatFileShares(chat.ID)
	case "share_directory":
		reportPhase("reading_shares")
		entries, err := engine.ListChatFiles(ctx, chat.ID, shareID, path)
		if err != nil {
			return nil, chatShareActionError(err, "could not list this share path")
		}
		return entries, nil
	case "share_search":
		reportPhase("searching_shares")
		results, err := engine.SearchChatFiles(ctx, chat.ID, shareID, stringArg(call.Arguments, "query"), stringArg(call.Arguments, "cursor"))
		if err != nil {
			return nil, chatShareActionError(err, "could not search this DomainShare")
		}
		return results, nil
	case "share_read":
		reportPhase("reading_file")
		return engine.readChatShareExcerpt(ctx, chat.ID, shareID, path, call.Arguments)
	case "attachment_read":
		reportPhase("reading_file")
		_, data, err := engine.Store.Attachment(chat.ID, stringArg(call.Arguments, "id"))
		if err != nil {
			return nil, errors.New("attachment not found in this chat")
		}
		return chatText(data)
	case domain.DeliverFileTool:
		reportPhase("delivering_file")
		return engine.deliverShortChatFile(ctx, chat, path)
	default:
		return nil, errors.New("tool is not available in short chats")
	}
}

func chatShareActionError(err error, fallback string) error {
	switch {
	case errors.Is(err, errChatShareUnavailable):
		return errChatShareUnavailable
	case errors.Is(err, fileshare.ErrAccessDenied):
		return errors.New("the server denied this user's access to the file share")
	case errors.Is(err, fileshare.ErrNotFound):
		return errors.New("the file share path was not found")
	case errors.Is(err, fileshare.ErrNoIndexedText):
		return errors.New("the document has no indexed text")
	case errors.Is(err, fileshare.ErrInvalidPath):
		return errors.New("invalid file share path")
	case errors.Is(err, fileshare.ErrTooLarge):
		return errors.New("the file share response exceeds the size limit")
	default:
		return errors.New(fallback)
	}
}

func (engine *Engine) activeChatOwner(chat domain.Agent) error {
	owner, err := engine.Store.UserAccount(chat.ChatOwnerID)
	if err != nil || owner.Disabled || chat.ProjectID != "" {
		return errors.New("chat owner is not active")
	}
	return nil
}

func chatText(data []byte) (string, error) {
	if len(data) > maxChatTextBytes {
		return "", errors.New("text file exceeds 64 KiB")
	}
	text := string(data)
	if !utf8.ValidString(text) || strings.ContainsRune(text, '\x00') {
		return "", errors.New("file is not UTF-8 text")
	}
	return text, nil
}
