package agent

import (
	"context"
	"crypto/rand"
	"crypto/subtle"
	"encoding/json"
	"net"
	"net/http"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

// Codex loads MCP tools from the current configuration when starting or
// resuming a thread. Only this turn's App Server can reach the loopback endpoint.
func (engine *Engine) codexMCP(ctx context.Context, record domain.Agent, session *codexproxy.Session, tunnel sshTunnel) (func(), error) {
	owner, err := engine.conversationOwner(record)
	if err != nil {
		return nil, err
	}
	turn := &codexTurnProjection{engine: engine, record: record}
	servers := make(map[string]*mcp.Server)
	if record.ProjectID != "" && record.ChatOwnerID == "" && tunnel != nil {
		servers["ssh"] = codexMCPServer(turn, "ssh", agentSSHTools,
			func(ctx context.Context, name string, args map[string]any) (any, error) {
				switch name {
				case agentSSHKnownHosts:
					return engine.editAgentSSHKnownHosts(record.ID, args)
				case agentGitToolName:
					return engine.runAgentGit(ctx, record, tunnel, args)
				default:
					return engine.runAgentSSH(ctx, record, tunnel, args)
				}
			})
		session.MCPServers = append(session.MCPServers, "ssh")
	}
	if connection, err := engine.HubFor(owner).Status(); err == nil && connection.Connected {
		servers["huggingface"] = codexMCPServer(turn, "huggingface", datasetTools(record.ChatOwnerID != ""), turn.datasetTool)
		session.MCPServers = append(session.MCPServers, "huggingface")
	}
	if _, sources, err := engine.githubSources(record.ProjectID); err == nil && len(sources) != 0 {
		servers["github"] = codexMCPServer(turn, "github", githubTools,
			func(ctx context.Context, tool string, args map[string]any) (any, error) {
				return engine.githubTool(ctx, record.ProjectID, tool, args)
			})
		session.MCPServers = append(session.MCPServers, "github")
	}
	if record.ChatOwnerID != "" {
		if shares, _ := engine.chatFileShares(record.ID); len(shares) != 0 {
			servers["fileshares"] = codexMCPServer(turn, "fileshares", []providers.Tool{{
				Name: domain.ShareDownloadTool,
				Description: "Download an original file from a private file share into this chat, including PDFs, images and spreadsheets. " +
					"Use the original path from share_search or share_directory. Returns a download link for the user and an attachment ID for run_code's attachmentIds. Limit: 16 MiB.",
				Schema: objectSchema(map[string]any{
					"shareId": textProperty("File share ID from share_list"),
					"path":    textProperty("Original file path relative to the share root"),
				}, "shareId", "path"),
			}}, func(ctx context.Context, name string, args map[string]any) (any, error) {
				return engine.shortChatTool(ctx, record, providers.Call{Name: name, Arguments: args})
			})
			session.MCPServers = append(session.MCPServers, "fileshares")
		}
		settings, err := engine.shortChatExecutionSettings()
		if err != nil {
			return nil, err
		}
		if settings.enabled() {
			workspace := &shortChatShellTurn{}
			servers["workspace"] = codexMCPServer(turn, "workspace", shortChatShellTools(),
				func(ctx context.Context, name string, args map[string]any) (any, error) {
					if name == shortChatShellTool {
						return engine.runShortChatShell(ctx, record, workspace, args)
					}
					return engine.shortChatTool(ctx, record, providers.Call{Name: name, Arguments: args})
				})
			session.MCPServers = append(session.MCPServers, "workspace")
		}
	}
	if len(servers) == 0 {
		return func() {}, nil
	}
	handler := mcp.NewStreamableHTTPHandler(func(request *http.Request) *mcp.Server {
		return servers[strings.TrimPrefix(request.URL.Path, "/")]
	}, &mcp.StreamableHTTPOptions{Stateless: true, JSONResponse: true})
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
	session.MCPURL, session.MCPKey = "http://"+listener.Addr().String(), key
	return func() {
		cancel()
		_ = listener.Close()
		_ = httpServer.Close()
	}, nil
}

func codexMCPServer(turn *codexTurnProjection, name string, specs []providers.Tool, run func(context.Context, string, map[string]any) (any, error)) *mcp.Server {
	server := mcp.NewServer(&mcp.Implementation{Name: "zentrale-" + name, Version: "1"}, nil)
	for _, spec := range specs {
		server.AddTool(&mcp.Tool{
			Name: spec.Name, Description: spec.Description, InputSchema: spec.Schema,
		}, func(ctx context.Context, request *mcp.CallToolRequest) (*mcp.CallToolResult, error) {
			var args map[string]any
			if err := json.Unmarshal(request.Params.Arguments, &args); err != nil {
				return nil, err
			}
			if err := turn.engine.setToolRunPhase(ctx, turn.record.ID, spec.Name); err != nil {
				return nil, err
			}
			defer turn.engine.setToolRunPhase(ctx, turn.record.ID, "model")

			result, err := run(ctx, spec.Name, args)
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
	return server
}

func (engine *Engine) setToolRunPhase(ctx context.Context, agentID, phase string) error {
	// Serialize with Stop and worker completion, including callbacks that
	// return after Codex has already abandoned their MCP requests.
	engine.configMu.Lock()
	defer engine.configMu.Unlock()
	if err := ctx.Err(); err != nil {
		return err
	}
	engine.setRunState(agentID, phase, nil)
	return nil
}
