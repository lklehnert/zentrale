package codexproxy

import (
	"context"
	"crypto/rand"
	"crypto/subtle"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/url"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/lklehnert/zentrale/ramdir"
)

type chatCompletion func(context.Context, domain.Provider, map[string]any) (map[string]any, error)

// Each App Server has exactly one model connection. Its only tool routes
// are the MCP servers attached to this turn, with a separate capability.
func serveSession(ctx context.Context, session Session, spec *launch) (func(), error) {
	provider := session.Provider
	spec.Token = rand.Text()
	var model http.Handler
	switch {
	case providers.UsesChatBridge(provider.Kind):
		if provider.Credential == "" {
			return nil, errors.New("chat provider API key required")
		}
		model = chatHandler(session, spec.Token, providers.New().ChatCompletion)
	case provider.Kind == "openai" || provider.Kind == "openrouter" || provider.Kind == "litellm" || provider.Kind == "opencode":
		target, err := url.Parse(provider.BaseURL)
		if err != nil {
			return nil, err
		}
		if provider.OwnerID != "" && provider.BaseURL != "https://api.openai.com/v1" && provider.BaseURL != "https://chatgpt.com/backend-api/codex" && provider.BaseURL != openRouterURL {
			return nil, errors.New("custom personal provider URLs are not supported")
		}
		transport := http.DefaultTransport
		if provider.OwnerID != "" || provider.BaseURL == openRouterURL {
			transport = guardedResponsesTransport
		}
		model = responsesHandler(target, session, spec.Token, transport)
	default:
		return nil, fmt.Errorf("provider %s requires a Codex Responses API endpoint", provider.Kind)
	}
	var handler http.Handler = model
	if session.MCPHandler != nil {
		spec.MCPKey = rand.Text()
		tools := http.StripPrefix("/mcp", session.MCPHandler)
		handler = http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			name, ok := strings.CutPrefix(r.URL.Path, "/mcp/")
			if !ok {
				model.ServeHTTP(w, r)
				return
			}
			if !slices.Contains(session.MCPServers, name) || !authorized(r, spec.MCPKey) {
				http.Error(w, "Unauthorized", http.StatusUnauthorized)
				return
			}
			r.Body = http.MaxBytesReader(w, r.Body, 64*1024)
			r.Header.Del("Authorization")
			tools.ServeHTTP(w, r)
		})
	}
	return serveSessionSocket(ctx, spec, handler)
}

func serveSessionSocket(ctx context.Context, spec *launch, handler http.Handler) (func(), error) {
	root := bridgeDirectory(socketDirectory(), spec.Temporary)
	if spec.Temporary {
		if err := ramdir.Check(root); err != nil {
			return nil, err
		}
	}
	spec.Bridge = filepath.Join(root, ".api-"+rand.Text())
	listener, err := net.Listen("unix", spec.Bridge)
	if err != nil {
		return nil, fmt.Errorf("create Codex session socket: %w", err)
	}
	lifetime, cancel := context.WithCancel(ctx)
	server := &http.Server{
		Handler: handler, BaseContext: func(net.Listener) context.Context { return lifetime },
		ReadHeaderTimeout: 5 * time.Second, ReadTimeout: time.Minute, IdleTimeout: time.Minute,
	}
	go func() { _ = server.Serve(listener) }()
	return func() { cancel(); _ = server.Close(); _ = listener.Close() }, nil
}

func authorized(r *http.Request, token string) bool {
	return token != "" && subtle.ConstantTimeCompare([]byte(r.Header.Get("Authorization")), []byte("Bearer "+token)) == 1
}

func localResponses(token string, websocket, webSearch bool, serve http.HandlerFunc) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if !authorized(r, token) {
			http.Error(w, "Unauthorized", http.StatusUnauthorized)
			return
		}
		// Never expose arbitrary provider paths, queries, redirects or CONNECT.
		allowed := r.Method == http.MethodPost && (r.URL.Path == "/responses" || webSearch && r.URL.Path == codexSearchPath)
		if r.Header.Get("Upgrade") != "" {
			allowed = websocket && r.Method == http.MethodGet && r.URL.Path == "/responses" && strings.EqualFold(r.Header.Get("Upgrade"), "websocket")
		}
		if !allowed || r.URL.IsAbs() || r.URL.RawPath != "" || r.URL.RawQuery != "" || r.URL.ForceQuery {
			http.NotFound(w, r)
			return
		}
		r.Body = http.MaxBytesReader(w, r.Body, 128<<20)
		serve(w, r)
	})
}

// Codex speaks Responses. The verified transports support Chat Completions.
func chatHandler(session Session, token string, complete chatCompletion) http.Handler {
	return localResponses(token, false, false, func(w http.ResponseWriter, r *http.Request) {
		raw, err := io.ReadAll(r.Body)
		var request wireObject
		if err != nil || json.Unmarshal(raw, &request) != nil {
			http.Error(w, "Invalid Responses request", http.StatusBadRequest)
			return
		}
		model := wireText(request["model"])
		if model == "" || model != session.Model.ID && model != session.ReviewerModelID {
			http.Error(w, "Invalid model for session", http.StatusForbidden)
			return
		}
		chat, tools, err := translateRequest(request)
		if err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)
			return
		}
		// Native reviews, summaries and other internal requests must never
		// appear in chat, even if they run on the same model. Require a main
		// turn's Zentrale tools and exclude structured output and subagents.
		_, shortChat := tools["attachment_read"]
		_, project := tools["attachment_restore"]
		attempt := complete
		if session.BeginPreview != nil && session.Provider.Kind == "redpill" &&
			!session.Side && !session.Temporary && model == session.Model.ID && model != session.ReviewerModelID &&
			request["stream"] == true && chat["response_format"] == nil && (shortChat || project) &&
			r.Header.Get("X-OpenAI-Subagent") == "" {
			attempt = func(ctx context.Context, provider domain.Provider, body wireObject) (wireObject, error) {
				appendText, discard := session.BeginPreview()
				defer discard()
				return complete(providers.WithChatPreview(ctx, appendText), provider, body)
			}
		}
		response, err := attempt.response(r.Context(), session, chat, tools)
		if err != nil {
			var failure *providers.HTTPError
			if errors.As(err, &failure) {
				http.Error(w, http.StatusText(failure.Status), failure.Status)
			} else {
				http.Error(w, err.Error(), http.StatusBadGateway)
			}
			return
		}
		if request["stream"] != true {
			w.Header().Set("Content-Type", "application/json")
			_ = json.NewEncoder(w).Encode(response)
			return
		}
		writeChatEvents(w, response)
	})
}

// Request one correction only for a verified reply rejected before any item
// reached Codex. Never retry transport, authentication or verification errors.
func (complete chatCompletion) response(ctx context.Context, session Session, chat wireObject, tools chatTools) (wireObject, error) {
	model := wireText(chat["model"])
	if chat["tool_choice"] == "none" {
		tools = nil
	}
	for attempt := 1; ; attempt++ {
		result, err := complete(ctx, session.Provider, chat)
		if err != nil {
			var failure *providers.HTTPError
			if errors.As(err, &failure) && failure.Status >= 400 && failure.Status <= 599 {
				return nil, failure
			}
			return nil, errors.New("Provider request failed. Check the API key, model access and any required attestation.")
		}
		response, err := translateResponse(model, result, tools)
		var invalid *toolCallError
		if !errors.As(err, &invalid) {
			return response, err
		}
		if !session.Temporary {
			slog.Warn("Rejected provider tool call", "provider", session.Provider.Kind, "model", model,
				"tool", invalid.tool, "reason", invalid.reason, "attempt", attempt)
		}
		// Record a discarded generation separately. Adding its tokens to the
		// corrected reply would inflate Codex's context window estimate.
		if session.RejectedToolUsage != nil && model == session.Model.ID && result["usage"] != nil {
			if err := session.RejectedToolUsage(providers.ChatUsage(result)); err != nil {
				return nil, errors.New("could not record provider usage")
			}
		}
		if attempt == 2 || ctx.Err() != nil || len(tools) == 0 {
			return nil, invalid
		}
		// Use a fixed diagnostic, never raw model text or arguments as instructions.
		chat["messages"] = append(chat["messages"].([]wireObject), wireObject{
			"role": "system",
			"content": "The last reply was discarded before execution (" + invalid.reason + "). " +
				"Provide a corrected reply. Use only the exact function names listed for this request. " +
				"Give each call a unique nonempty ID and one JSON object matching its parameters. " +
				"Escape quotes, backslashes and newlines in strings. Split long commands into smaller steps.",
		})
	}
}

// Send no text or executable tool call to Codex until the complete reply has passed
// the provider's authentication, decryption and receipt checks.
func writeChatEvents(w http.ResponseWriter, response wireObject) {
	w.Header().Set("Content-Type", "text/event-stream")
	sequence := 0
	event := func(name string, fields wireObject) {
		fields["type"] = name
		fields["sequence_number"] = sequence
		sequence++
		data, _ := json.Marshal(fields)
		_, _ = fmt.Fprintf(w, "data: %s\n\n", data)
	}

	event("response.created", wireObject{"response": wireObject{
		"id": response["id"], "status": "in_progress",
		"model": response["model"], "output": []any{},
	}})
	for i, item := range response["output"].([]wireObject) {
		if item["type"] == "message" {
			event("response.output_item.added", wireObject{"output_index": i, "item": wireObject{
				"id": item["id"], "type": "message", "role": "assistant",
				"status": "in_progress", "content": []any{},
			}})
			event("response.output_text.delta", wireObject{
				"item_id": item["id"], "output_index": i, "content_index": 0,
				"delta": item["content"].([]wireObject)[0]["text"],
			})
		}
		event("response.output_item.done", wireObject{"output_index": i, "item": item})
	}
	event("response.completed", wireObject{"response": response})
}
