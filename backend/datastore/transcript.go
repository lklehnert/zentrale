package datastore

import (
	"database/sql"
	"encoding/json"
	"strings"
)

// TranscriptBefore pages messages and terminal goal snapshots together. Goals
// are UI history entries only: they never enter the model's message context.
// The union also covers existing installations without a history migration.
func (instance *Instance) TranscriptBefore(agentID string, limit int, beforeID string) ([]map[string]any, error) {
	return instance.TranscriptBeforeFields(agentID, limit, beforeID, nil)
}

// TranscriptBeforeFields selects the page using only IDs and positions, then
// projects the selected messages in SQL. Large wire payloads must not enter Go
// just because a conversation requests its compact UI transcript.
func (instance *Instance) TranscriptBeforeFields(agentID string, limit int, beforeID string, fields []string) ([]map[string]any, error) {
	return instance.transcriptBeforeFields(agentID, limit, beforeID, fields, false)
}

func (instance *Instance) PromptsBeforeFields(agentID string, limit int, beforeID string, fields []string) ([]map[string]any, error) {
	return instance.transcriptBeforeFields(agentID, limit, beforeID, fields, true)
}

func (instance *Instance) transcriptBeforeFields(agentID string, limit int, beforeID string, fields []string, promptsOnly bool) ([]map[string]any, error) {
	if instance == nil || instance.Closed() {
		return nil, errClosed
	}
	if limit < 1 || limit > 100 {
		limit = 100
	}
	projection, params := resourceProjection(fields)
	query := strings.Replace(layout.Transcript, "@projection@", projection, 1)
	args := append([]any{sql.Named("agent", agentID), sql.Named("before", beforeID),
		sql.Named("prompts", promptsOnly), sql.Named("limit", limit)}, params...)
	rows, err := instance.readDB().Query(query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := []map[string]any{}
	for rows.Next() {
		var id, encoded string
		var goal bool
		if err := rows.Scan(&id, &encoded, &goal); err != nil {
			return nil, err
		}
		var value map[string]any
		if err := json.Unmarshal([]byte(encoded), &value); err != nil {
			return nil, err
		}
		if goal {
			value = map[string]any{
				"id": id, "agentId": agentID, "role": "goal", "content": encoded,
				"createdAt": value["updatedAt"], "wire": "", "callId": "", "toolName": "",
			}
		}
		result = append(result, value)
	}
	return result, rows.Err()
}
