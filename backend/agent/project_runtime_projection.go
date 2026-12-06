package agent

import (
	"encoding/json"
	"strings"

	"github.com/lklehnert/zentrale/domain"
)

const compactProjectWindow = 16384

// Keep the full persisted runtime snapshots for diagnostics. A small model
// gets the essentials and can query collections it needs for the next step.
func projectRuntimeForModel(snapshots []domain.RuntimeContext, window int) []domain.RuntimeContext {
	if window <= 0 || window > compactProjectWindow {
		return snapshots
	}
	maxBytes := max(1200, window/3)
	var projected []domain.RuntimeContext
	for index, snapshot := range snapshots {
		if len(snapshot.Content) <= maxBytes {
			continue
		}
		header, body, found := strings.Cut(snapshot.Content, "\n")
		var fields map[string]json.RawMessage
		if !found || json.Unmarshal([]byte(body), &fields) != nil {
			continue
		}
		view := map[string]json.RawMessage{
			"details": json.RawMessage(JSON("Some runtime details are outside the input budget. Use note_list, question_list, get_goal, job_status, resource_list or tool_search when you need exact current state.")),
		}
		used := len(header) + 1 + len(JSON(view))
		for _, field := range []string{
			"project", "agent", "questions", "goal", "plan", "notes", "runningJobs", "completedJobs",
			"executionResources", "sources", "storage", "teamwork", "mcpServers",
		} {
			value := fields[field]
			cost := len(field) + len(value) + 4
			if value == nil || used+cost > maxBytes {
				continue
			}
			view[field] = value
			used += cost
		}
		if projected == nil {
			projected = append([]domain.RuntimeContext(nil), snapshots...)
		}
		projected[index].Content = header + "\n" + JSON(view)
	}
	if projected != nil {
		return projected
	}
	return snapshots
}
