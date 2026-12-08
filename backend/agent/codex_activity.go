package agent

import (
	"encoding/json"
	"log/slog"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/lklehnert/zentrale/domain"
)

type codexTurnItem struct {
	ID, Type, Text, Phase string
	Tool, Status, Query   string
	Command, Cwd, Path    string
	AggregatedOutput      string
	ExitCode              *int
	Namespace             *string
	Success               *bool
	Arguments, Results    json.RawMessage
	ContentItems          []struct{ Type, Text string }
	Action                struct {
		Type, Query, URL, Pattern string
		Queries                   []string
	}
}

func (turn *codexTurnProjection) projectActivity(item codexTurnItem, completed bool) {
	if item.ID == "" {
		return
	}
	var name string
	var arguments, result any
	var failure string
	switch item.Type {
	case "commandExecution":
		name = "exec"
		arguments = map[string]string{"command": item.Command, "workdir": item.Cwd}
		if completed {
			output, _ := outputPreview(item.AggregatedOutput, 4096)
			result = map[string]any{"output": output, "status": item.Status, "exitCode": item.ExitCode}
			if item.Status == "declined" {
				failure = "auto-approval denied: Codex declined this command"
			}
		}
	case "imageView":
		name = "view_image"
		arguments = map[string]string{"path": item.Path}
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
			return
		}
		for _, tool := range turn.tools {
			if tool.Name == item.Tool {
				name = tool.Name
				break
			}
		}
		if name == "" {
			return
		}
		arguments = item.Arguments
		var output strings.Builder
		for _, content := range item.ContentItems {
			if content.Type == "inputText" {
				if output.Len() > 0 {
					output.WriteByte('\n')
				}
				output.WriteString(content.Text)
			}
			if output.Len() >= 8192 {
				break
			}
		}
		if item.Status == "failed" || item.Success != nil && !*item.Success {
			failure, _ = outputPreview(output.String(), 1024)
			if failure == "" {
				failure = "failed"
			}
		} else if output.Len() != 0 {
			if json.Valid([]byte(output.String())) && output.Len() <= 8192 {
				result = json.RawMessage(output.String())
			} else {
				result = activityPreview(output.String(), 8192)
			}
		}
	default:
		return
	}
	turn.saveActivity(item.ID, name, arguments, result, failure, completed)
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

func (turn *codexTurnProjection) saveActivity(id, name string, arguments, result any, failure string, completed bool) {
	message, started := turn.activeTools[id]
	if !started {
		messageID := "codex-tool:" + turn.writer.state.ID + ":" + id
		message = domain.Message{
			ID: messageID, CallID: messageID, AgentID: turn.record.ID, Role: "tool",
			CreatedAt: time.Now().UTC(),
		}
	}
	message.ToolName = name
	message.Wire = JSON(map[string]any{"name": name, "id": message.CallID, "arguments": activityPreview(arguments, 4096)})
	if completed {
		delete(turn.activeTools, id)
		message.Content = JSON(map[string]any{"result": activityPreview(result, 8192), "error": failure})
		if name == domain.DeliverFileTool && failure == "" {
			var delivery domain.FileDelivery
			if raw, ok := result.(json.RawMessage); ok && json.Unmarshal(raw, &delivery) == nil &&
				delivery.Attachment.AgentID == turn.record.ID && strings.HasPrefix(delivery.Attachment.ID, domain.DeliveredAttachmentPrefix) {
				message.Attachments = []domain.Attachment{delivery.Attachment}
			}
		}
	} else {
		if started {
			return
		}
		if turn.activeTools == nil {
			turn.activeTools = make(map[string]domain.Message)
		}
		message.Content = `{"status":"running"}`
		turn.activeTools[id] = message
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
