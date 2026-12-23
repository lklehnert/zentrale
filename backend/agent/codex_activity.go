package agent

import (
	"encoding/json"
	"log/slog"
	"slices"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

type codexTurnItem struct {
	ID, Type, Text, Phase      string
	Tool, Status, Query        string
	Name                       string
	Command, Cwd, Path         string
	AggregatedOutput           string
	ExitCode                   *int
	Namespace                  *string
	Success                    *bool
	Arguments, Results, Output json.RawMessage
	ContentItems               []codexTextItem
	Changes                    []struct{ Path, Diff string }
	Error                      *struct{ Message string }
	Result                     *struct {
		Content           []codexTextItem
		StructuredContent json.RawMessage
	}
	Action struct {
		Type, Query, URL, Pattern string
		Queries                   []string
	}
}

type codexTextItem struct{ Type, Text string }

type codexActivity struct {
	name              string
	arguments, result any
	failure           string
}

func codexToolOutput(content []codexTextItem) string {
	var output []string
	size := 0
	for _, block := range content {
		if block.Type == "inputText" || block.Type == "text" {
			output = append(output, block.Text)
			size += len(block.Text)
			if size >= 8192 {
				break
			}
		}
	}
	return strings.Join(output, "\n")
}

func (item codexTurnItem) activity() codexActivity {
	var name string
	var arguments, result any
	var failure string
	switch item.Type {
	case "commandExecution":
		name = "exec"
		arguments = map[string]string{"command": item.Command, "workdir": item.Cwd}
		if item.Status != "inProgress" {
			output, _ := outputPreview(item.AggregatedOutput, 4096)
			result = map[string]any{"output": output, "status": item.Status, "exitCode": item.ExitCode}
			if item.Status == "declined" {
				failure = "auto-approval denied: Codex declined this command"
			}
		}
	case "imageView":
		name = "view_image"
		arguments = map[string]string{"path": item.Path}
	case "fileChange":
		name = "apply_patch"
		var paths, patches []string
		size := 0
		for _, change := range item.Changes {
			paths = append(paths, change.Path)
			if size < 3072 && change.Diff != "" {
				prefix, _ := outputPreview(change.Diff, 3072-size)
				patches = append(patches, change.Path+"\n"+prefix)
				size += len(prefix) + len(change.Path) + 1
			}
		}
		arguments = map[string]string{"path": strings.Join(paths, ", "), "input": strings.Join(patches, "\n")}
	case "plan":
		name = "update_plan"
		result = item.Text
	case "contextCompaction":
		name = "context_compact"
	case "collabAgentToolCall":
		switch item.Tool {
		case "spawnAgent":
			name = "spawn_agent"
		case "wait":
			name = "wait_agent"
		case "sendInput", "sendMessage", "followupTask":
			name = "steer_agent"
		case "closeAgent":
			name = "close_agent"
		case "interruptAgent":
			name = "interrupt_agent"
		case "resumeAgent":
			name = "resume_agent"
		case "listAgents":
			name = "list_agents"
		default:
			name = "coordinate_agents"
		}
	case "mcpToolCall":
		name = item.Tool
		arguments = item.Arguments
		if item.Error != nil {
			failure, _ = outputPreview(item.Error.Message, 1024)
		}
		if item.Result != nil {
			result = item.Result.StructuredContent
			if len(item.Result.StructuredContent) == 0 || string(item.Result.StructuredContent) == "null" {
				result = codexToolOutput(item.Result.Content)
			}
		}
	case "functionCallOutput":
		switch item.Name {
		case "tool_search", "get_goal", "create_goal", "update_goal":
			name, result = item.Name, item.Output
		case "thread_history":
			name = "history"
		}
	case "webSearch":
		name = "web_search"
		switch item.Action.Type {
		case "openPage", "findInPage":
			name = "web_read"
			arguments = map[string]string{"url": item.Action.URL, "pattern": item.Action.Pattern}
		default:
			query := item.Action.Query
			if query == "" {
				query = strings.Join(item.Action.Queries, ", ")
			}
			if query == "" {
				query = item.Query
			}
			arguments = map[string]string{"query": query}
			if len(item.Results) > 0 && string(item.Results) != "null" {
				result = map[string]json.RawMessage{"results": item.Results}
			}
		}
	case "dynamicToolCall":
		if item.Namespace != nil && *item.Namespace != "" {
			break
		}
		name, arguments = item.Tool, item.Arguments
		if name == humanizerAction {
			// A batch easily exceeds the activity preview limit. Keep the
			// metadata as valid JSON without copying private drafts into it.
			var request struct {
				Text    string
				Texts   []string
				Network bool
			}
			if json.Unmarshal(item.Arguments, &request) == nil {
				count := len(request.Texts)
				if request.Text != "" {
					count++
				}
				arguments = map[string]any{"network": request.Network, "passages": count}
			}
		}
		output := codexToolOutput(item.ContentItems)
		if item.Status == "failed" || item.Success != nil && !*item.Success {
			failure, _ = outputPreview(output, 1024)
			if failure == "" {
				failure = "failed"
			}
		} else if output != "" {
			if len(output) <= 8192 && json.Valid([]byte(output)) {
				result = json.RawMessage(output)
			} else {
				result, _ = outputPreview(output, 8192)
			}
		}
	}
	if failure == "" && item.Status == "declined" {
		failure = "auto-approval denied: Codex declined this action"
	}
	if failure == "" && item.Status == "failed" && item.Type != "commandExecution" {
		failure = "failed"
	}
	return codexActivity{name, arguments, result, failure}
}

func activityPreview(value any, limit int) any {
	if value == nil {
		return nil
	}
	encoded := JSON(value)
	if len(encoded) <= limit {
		return value
	}
	end := limit - len("…")
	for !utf8.RuneStart(encoded[end]) {
		end--
	}
	return encoded[:end] + "…"
}

func (activity codexActivity) message(agentID, id string, createdAt time.Time, completed bool) domain.Message {
	message := domain.Message{
		ID: id, CallID: id, AgentID: agentID, Role: "tool",
		CreatedAt: createdAt, ToolName: activity.name,
		Wire: JSON(map[string]any{"name": activity.name, "id": id, "arguments": activityPreview(activity.arguments, 4096)}),
	}
	if completed {
		message.Content = JSON(map[string]any{"result": activityPreview(activity.result, 8192), "error": activity.failure})
		if (activity.name == domain.DeliverFileTool || activity.name == domain.HuggingFaceDownloadTool || activity.name == domain.ShareDownloadTool) && activity.failure == "" {
			var delivery domain.FileDelivery
			if raw, ok := activity.result.(json.RawMessage); ok && json.Unmarshal(raw, &delivery) == nil &&
				delivery.Attachment.AgentID == agentID && strings.HasPrefix(delivery.Attachment.ID, domain.DeliveredAttachmentPrefix) {
				message.Attachments = []domain.Attachment{delivery.Attachment}
			}
		}
	} else {
		message.Content = `{"status":"running"}`
	}
	return message
}

func codexActivityID(turnID, itemID string) string {
	return "codex-item:" + turnID + ":" + itemID
}

func (turn *codexTurnProjection) hasCodexTool(name string) bool {
	// Older threads can still have the original dynamic delivery tool.
	return turn.record.ChatOwnerID != "" && name == domain.DeliverFileTool ||
		slices.ContainsFunc(turn.tools, func(tool providers.Tool) bool { return tool.Name == name })
}

func (turn *codexTurnProjection) projectActivity(turnID string, item codexTurnItem, completed bool) {
	if item.ID == "" || item.Type == "dynamicToolCall" &&
		!turn.hasCodexTool(item.Tool) {
		return
	}
	activity := item.activity()
	if activity.name == "" {
		return
	}
	pending, started := turn.activeTools[item.ID]
	if started && !completed {
		return
	}
	at := time.Now().UTC()
	if started {
		at = pending.CreatedAt
	}
	id := codexActivityID(turnID, item.ID)
	if turnID == "" {
		id = "codex-tool:" + turn.threadID + ":" + item.ID
	}
	if started {
		id = pending.ID
	}
	message := activity.message(turn.record.ID, id, at, completed)
	if completed {
		delete(turn.activeTools, item.ID)
	} else {
		if turn.activeTools == nil {
			turn.activeTools = make(map[string]domain.Message)
		}
		turn.activeTools[item.ID] = message
	}
	turn.persistActivity(message)
}

func (turn *codexTurnProjection) finishActivities() {
	for _, message := range turn.activeTools {
		message.Content = `{"status":"interrupted"}`
		turn.persistActivity(message)
	}
}

func (turn *codexTurnProjection) persistActivity(message domain.Message) {
	if err := turn.engine.persistMessage(message); err != nil {
		slog.Warn("persist Codex tool activity", "agent", turn.record.ID, "tool", message.ToolName, "error", err)
	}
}
