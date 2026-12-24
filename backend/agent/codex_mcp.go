package agent

import (
	"context"
	"net/http"
	"strings"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

// Codex loads MCP tools from the current configuration when starting or
// resuming a thread. The session bridge authenticates the MCP routes for this turn.
func (engine *Engine) codexMCP(record domain.Agent, session *codexproxy.Session, tunnel sshTunnel, web webConfig) error {
	owner, err := engine.conversationOwner(record)
	if err != nil {
		return err
	}
	turn := &codexTurnProjection{engine: engine, record: record}
	servers := make(map[string]http.Handler)
	register := func(name string, specs []providers.Tool, run func(context.Context, string, map[string]any) (any, error)) {
		servers[name] = codexproxy.ToolEndpoint(name, specs, func(ctx context.Context, tool string, args map[string]any) (any, error) {
			if err := turn.engine.setToolRunPhase(ctx, turn.record.ID, tool); err != nil {
				return nil, err
			}
			defer turn.engine.setToolRunPhase(ctx, turn.record.ID, "model")
			return run(ctx, tool, args)
		})
	}

	if web.Provider != "auto" {
		// Resumed threads keep their original dynamic tools. Threads with
		// hosted web tools therefore need a per-session MCP replacement.
		hosted, _ := session.ProviderWebTools()
		session.EnableWeb = false
		if hosted {
			register("research", webTools(false, false), web.call)
		}
	}
	if record.ProjectID != "" && record.ChatOwnerID == "" && tunnel != nil {
		register("ssh", agentSSHTools,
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
	}
	if connection, err := engine.HubFor(owner).Status(); err == nil && connection.Connected {
		register("huggingface", datasetTools(record.ChatOwnerID != ""), turn.datasetTool)
	}
	if _, sources, err := engine.githubSources(record.ProjectID); err == nil && len(sources) != 0 {
		register("github", githubTools,
			func(ctx context.Context, tool string, args map[string]any) (any, error) {
				return engine.githubTool(ctx, record.ProjectID, tool, args)
			})
	}
	if record.ChatOwnerID != "" {
		if shares, _ := engine.chatFileShares(record.ID); len(shares) != 0 {
			register("fileshares", []providers.Tool{{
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
					tools = append(tools, conversationGitTool())
					break
				}
			}
			register("workspace", tools,
				func(ctx context.Context, name string, args map[string]any) (any, error) {
					if name == agentGitToolName {
						return engine.conversationGit(ctx, record, workspace, args)
					}
					if name == shortChatShellTool {
						return engine.runShortChatShell(ctx, record, workspace, args)
					}
					return engine.shortChatTool(ctx, record, providers.Call{Name: name, Arguments: args})
				})
		}
	}
	session.MCP = servers
	return nil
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
