package agent

import (
	"context"
	"crypto/rand"
	"crypto/subtle"
	"encoding/json"
	"net"
	"net/http"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/domain"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

// MCP is loaded by the current App Server configuration on resume, including
// for threads created before dataset tools were available. Each endpoint is
// tied to one Zentrale turn and has a fresh loopback-only bearer.
func (engine *Engine) codexDatasetMCP(ctx context.Context, record domain.Agent, session *codexproxy.Session) (func(), error) {
	owner, err := engine.conversationOwner(record)
	if err != nil {
		return nil, err
	}
	connection, err := engine.HubFor(owner).Status()
	if err != nil || !connection.Connected {
		return func() {}, nil
	}

	server := mcp.NewServer(&mcp.Implementation{Name: "zentrale-huggingface", Version: "1"}, nil)
	turn := &codexTurnProjection{engine: engine, record: record}
	for _, spec := range datasetTools(record.ChatOwnerID != "") {
		server.AddTool(&mcp.Tool{
			Name: spec.Name, Description: spec.Description, InputSchema: spec.Schema,
		}, func(ctx context.Context, request *mcp.CallToolRequest) (*mcp.CallToolResult, error) {
			var args map[string]any
			if err := json.Unmarshal(request.Params.Arguments, &args); err != nil {
				return nil, err
			}
			engine.setRunState(record.ID, spec.Name, nil)
			defer engine.setRunState(record.ID, "model", nil)

			result, err := turn.datasetTool(ctx, spec.Name, args)
			if err != nil {
				return &mcp.CallToolResult{IsError: true, Content: []mcp.Content{&mcp.TextContent{Text: err.Error()}}}, nil
			}
			if text, ok := result.(string); ok {
				return &mcp.CallToolResult{Content: []mcp.Content{&mcp.TextContent{Text: text}}}, nil
			}
			data, err := json.Marshal(result)
			if err != nil {
				return nil, err
			}
			return &mcp.CallToolResult{
				StructuredContent: result, Content: []mcp.Content{&mcp.TextContent{Text: string(data)}},
			}, nil
		})
	}
	handler := mcp.NewStreamableHTTPHandler(func(*http.Request) *mcp.Server { return server },
		&mcp.StreamableHTTPOptions{Stateless: true, JSONResponse: true})
	listener, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithCancel(ctx)
	key := rand.Text()
	httpServer := &http.Server{
		ReadHeaderTimeout: 5 * time.Second,
		BaseContext:       func(net.Listener) context.Context { return ctx },
		Handler: http.HandlerFunc(func(writer http.ResponseWriter, request *http.Request) {
			if subtle.ConstantTimeCompare([]byte(request.Header.Get("Authorization")), []byte("Bearer "+key)) != 1 {
				http.Error(writer, "unauthorized", http.StatusUnauthorized)
				return
			}
			request.Body = http.MaxBytesReader(writer, request.Body, 64*1024)
			handler.ServeHTTP(writer, request)
		}),
	}
	go func() { _ = httpServer.Serve(listener) }()
	session.DatasetURL, session.DatasetKey = "http://"+listener.Addr().String(), key
	return func() {
		cancel()
		_ = listener.Close()
		_ = httpServer.Close()
	}, nil
}
