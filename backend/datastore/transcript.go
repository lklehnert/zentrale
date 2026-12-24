package datastore

import (
	"database/sql"
	"encoding/json"
	"strings"
)

const transcriptMessage = `SELECT id,id AS resource_id,'message' AS kind,created_at AS instant,false AS goal FROM transcript`
const transcriptGoal = `SELECT 'goal:' || id AS id,id AS resource_id,'goal_history' AS kind,data->>'updatedAt' AS instant,true AS goal
	FROM transcript WHERE kind='goal_history' AND parent_id=:agent
	AND data->>'status' IN ('complete','cancelled','superseded')`

// Normal writes use fixed-width UTC timestamps. Imported rows can carry
// different UTC offsets and fractional precision.
const transcriptUTC = `(length(created_at)=35 AND substr(created_at,11,1)=' ' AND substr(created_at,30)='+00:00')`

func transcriptPositions(entries string) string {
	return `SELECT id,resource_id,kind,goal,
		strftime('%Y-%m-%dT%H:%M:%S',substr(instant,1,19)||zone) || '.' || substr(fraction||'000000000',1,9) AS position
	FROM (
		SELECT *, ltrim(fraction_zone,'0123456789') AS zone,
			substr(fraction_zone,1,length(fraction_zone)-length(ltrim(fraction_zone,'0123456789'))) AS fraction
		FROM (
			SELECT *, CASE WHEN substr(instant,20,1)='.' THEN substr(instant,21) ELSE substr(instant,20) END AS fraction_zone
			FROM (` + entries + `)
		)
	)`
}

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
	messages := transcriptMessage + ` INDEXED BY transcript_page WHERE kind='message' AND parent_id=:agent`
	goals := ` UNION ALL ` + transcriptGoal
	if promptsOnly {
		messages += ` AND data->>'role'='user' AND trim(data->>'content', char(9,10,13,32))<>''`
		goals = ""
	}
	query := "WITH "
	args := []any{sql.Named("agent", agentID), sql.Named("limit", limit)}
	recent := messages + ` AND ` + transcriptUTC
	before := ""
	if beforeID != "" {
		cursor := transcriptMessage + ` WHERE kind='message' AND parent_id=:agent AND id=:before`
		if strings.HasPrefix(beforeID, "goal:") {
			cursor += ` UNION ALL ` + transcriptGoal + ` AND transcript.id=substr(:before,6) LIMIT 1`
		}
		query += `anchor AS MATERIALIZED (` + transcriptPositions(cursor) + `), `
		args = append(args, sql.Named("before", beforeID))
		// Convert the anchor (including a goal or imported row) to the index's
		// UTC format so the ordinary message scan can start at the cursor.
		recent += ` AND (created_at,id)<(
			SELECT substr(position,1,10)||' '||substr(position,12)||'+00:00',id FROM anchor
		)`
		before = ` WHERE (position,id)<(SELECT position,id FROM anchor)`
	}
	query += `recent AS (` + recent + ` ORDER BY created_at DESC,id DESC LIMIT :limit),
		entries AS (
			SELECT * FROM recent
			UNION ALL ` + messages + ` AND NOT ` + transcriptUTC + goals + `
		), page AS MATERIALIZED (` + transcriptPositions("SELECT * FROM entries") + before + `
			ORDER BY position DESC,id DESC LIMIT :limit
		)`
	projection, projectionArgs := resourceProjection(fields)
	// Goal snapshots retain their full serialized content as a synthetic message.
	query += ` SELECT p.id, CASE WHEN p.goal THEN r.data ELSE (` + projection + `) END, p.goal
		FROM page p JOIN transcript r ON r.kind=p.kind AND r.id=p.resource_id
		ORDER BY p.position DESC,p.id DESC`
	args = append(args, projectionArgs...)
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
