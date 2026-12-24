package agent

import (
	"context"
	"encoding/json"
	"net/http"
	"strings"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

// Codex loads MCP tools from the current configuration when starting or
// resuming a thread. The session bridge authenticates the MCP routes for this turn.
func (engine *Engine) codexMCP(record domain.Agent, session *codexproxy.Session, tunnel sshTunnel, web webConfig) error {
	owner, err := engine.conversationOwner(record)
	if err != nil {
		return err
	}
	turn := &codexTurnProjection{engine: engine, record: record}
	servers := make(map[string]*mcp.Server)
	if web.Provider != "auto" {
		// Resumed threads keep their original dynamic tools. Threads with
		// hosted web tools therefore need a per-session MCP replacement.
		hosted, _ := session.ProviderWebTools()
		session.EnableWeb = false
		if hosted {
			servers["research"] = codexMCPServer(turn, "research", webTools(false, false), web.call)
			session.MCPServers = append(session.MCPServers, "research")
		}
	}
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
		settings, err := engine.chatExecution(record)
		if err != nil {
			return err
		}
		if settings.enabled() {
			workspace := &shortChatShellTurn{}
			tools := shortChatShellTools()
			for _, repo := range record.Repositories {
				if !strings.HasPrefix(repo.URL, "https://") {
					git := agentGitTool
					git.Description = "Git via this chat's SSH key. Use a configured SSH URL exactly. For a new checkout run git init in run_code, fetch HEAD, then check out FETCH_HEAD."
					tools = append(tools, git)
					break
				}
			}
			servers["workspace"] = codexMCPServer(turn, "workspace", tools,
				func(ctx context.Context, name string, args map[string]any) (any, error) {
					if name == agentGitToolName {
						return engine.conversationGit(ctx, record, workspace, args)
					}
					if name == shortChatShellTool {
						return engine.runShortChatShell(ctx, record, workspace, args)
					}
					return engine.shortChatTool(ctx, record, providers.Call{Name: name, Arguments: args})
				})
			session.MCPServers = append(session.MCPServers, "workspace")
		}
	}
	if len(servers) == 0 {
		return nil
	}
	session.MCPHandler = mcp.NewStreamableHTTPHandler(func(request *http.Request) *mcp.Server {
		return servers[strings.TrimPrefix(request.URL.Path, "/")]
	}, &mcp.StreamableHTTPOptions{Stateless: true, JSONResponse: true})
	return nil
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
