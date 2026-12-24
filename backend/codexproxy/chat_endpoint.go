//go:build cgo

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

type Session struct {
	Directory        string
	HistoryDirectory string
	Side             bool
	Temporary        bool
	DisableGoals     bool
	MCPHandler       http.Handler
	MCPServers       []string
	Provider         domain.Provider
	Model            domain.LanguageModel
	ReviewerModelID  string
	ReviewerEffort   string
	Relay            string
	CacheKey         string
	EnableWeb        bool

	// Verified but discarded generations never reach Codex's usage events.
	RejectedToolUsage func(providers.Result) error
	// One transient display per inference attempt, including corrections.
	BeginPreview func() (appendText func(string), discard func())
}

func (session Session) websocket() bool {
	p := session.Provider
	endpoint, err := url.Parse(p.BaseURL)
	return err == nil && p.Kind == "openai" && (p.ResponsesTransport == "websocket" ||
		p.ResponsesTransport != "http" && endpoint.Scheme == "https" &&
			(endpoint.Host == "api.openai.com" || endpoint.Host == "chatgpt.com"))
}

func StartSession(ctx context.Context, session Session) (*Client, error) {
	if err := providers.Validate(&session.Provider); err != nil {
		return nil, err
	}
	spec := launch{
		Version: launchVersion(session.Temporary), Directory: session.Directory, HistoryDirectory: session.HistoryDirectory,
		Relay: session.Relay, ModelID: session.Model.ID, ReviewerModelID: session.ReviewerModelID,
		Web: session.webProvider(), Websocket: session.websocket(), Buffered: providers.UsesChatBridge(session.Provider.Kind),
		Temporary: session.Temporary, Side: session.Side, DisableGoals: session.DisableGoals, MCPServers: session.MCPServers,
	}
	stop, err := serveSession(ctx, session, &spec)
	if err != nil {
		return nil, err
	}
	client, err := start(ctx, spec)
	if err != nil {
		stop()
		return nil, err
	}
	client.closeEndpoint = stop
	return client, nil
}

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
		if err != nil {
			http.Error(w, "Invalid Responses request", http.StatusBadRequest)
			return
		}
		if session.reviewRequest(r) {
			var fields wireObject
			if json.Unmarshal(raw, &fields) != nil || fields == nil {
				http.Error(w, "Invalid review request", 400)
				return
			}
			session.configureReview(fields)
			raw, err = json.Marshal(fields)
			if err != nil {
				http.Error(w, "Invalid review request", 400)
				return
			}
		}
		request, status, err := translateRequest(raw, session.Model.ID, session.ReviewerModelID)
		if err != nil {
			http.Error(w, err.Error(), status)
			return
		}
		chat, tools := request.Chat, request.Tools
		model := wireText(chat["model"])
		// Native reviews, summaries and other internal requests must never
		// appear in chat, even if they run on the same model. Require a main
		// turn's Zentrale tools and exclude structured output and subagents.
		_, shortChat := tools["attachment_read"]
		_, project := tools["attachment_restore"]
		attempt := complete
		if session.BeginPreview != nil && session.Provider.Kind == "redpill" &&
			!session.Side && !session.Temporary && model == session.Model.ID && model != session.ReviewerModelID &&
			request.Stream && chat["response_format"] == nil && (shortChat || project) &&
			r.Header.Get("X-OpenAI-Subagent") == "" {
			attempt = func(ctx context.Context, provider domain.Provider, body wireObject) (wireObject, error) {
				appendText, discard := session.BeginPreview()
				defer discard()
				return complete(providers.WithChatPreview(ctx, appendText), provider, body)
			}
		}
		response, err := attempt.response(r.Context(), session, request)
		if err != nil {
			var failure *providers.HTTPError
			if errors.As(err, &failure) {
				http.Error(w, http.StatusText(failure.Status), failure.Status)
			} else {
				http.Error(w, err.Error(), http.StatusBadGateway)
			}
			return
		}
		if request.Stream {
			w.Header().Set("Content-Type", "text/event-stream")
		} else {
			w.Header().Set("Content-Type", "application/json")
		}
		_, _ = io.WriteString(w, response)
	})
}

// Request one correction only for a verified reply rejected before any item
// reached Codex. Never retry transport, authentication or verification errors.
func (complete chatCompletion) response(ctx context.Context, session Session, request chatRequest) (string, error) {
	chat, tools := request.Chat, request.Tools
	model := wireText(chat["model"])
	if chat["tool_choice"] == "none" {
		tools = nil
	}
	for attempt := 1; ; attempt++ {
		result, err := complete(ctx, session.Provider, chat)
		if err != nil {
			var failure *providers.HTTPError
			if errors.As(err, &failure) && failure.Status >= 400 && failure.Status <= 599 {
				return "", failure
			}
			return "", errors.New("Provider request failed. Check the API key, model access and any required attestation.")
		}
		response, err := translateResponse(model, result, tools, request.Stream)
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
				return "", errors.New("could not record provider usage")
			}
		}
		if attempt == 2 || ctx.Err() != nil || len(tools) == 0 {
			return "", invalid
		}
		// Use a fixed diagnostic, never raw model text or arguments as instructions.
		chat["messages"] = append(wireArray(chat["messages"]), wireObject{
			"role": "system",
			"content": "The last reply was discarded before execution (" + invalid.reason + "). " +
				"Provide a corrected reply. Use only the exact function names listed for this request. " +
				"Give each call a unique nonempty ID and one JSON object matching its parameters. " +
				"Escape quotes, backslashes and newlines in strings. Split long commands into smaller steps.",
		})
	}
}
