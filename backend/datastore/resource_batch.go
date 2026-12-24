package datastore

import (
	"context"
	"encoding/json"
	"errors"
)

// Early diffs used the message ID as their own key. New messages can own
// several named files. Use exactly the same expression for the index and seek.
const changeMessage = `coalesce(nullif(data->>'messageId',''),id)`

// AddMessageDetails fetches the requested parts of one transcript page in a
// single snapshot. Only the message IDs in the page can trigger index seeks.
func (i *Instance) AddMessageDetails(agent string, messages []map[string]any, activities bool, fields []string) error {
	if len(messages) == 0 || !activities && len(fields) == 0 {
		return nil
	}
	if agent == "" || len(messages) > 500 {
		return errors.New("invalid transcript page")
	}
	ids := make([]string, len(messages))
	for j, m := range messages {
		ids[j], _ = m["id"].(string)
	}
	keys, err := json.Marshal(ids)
	if err != nil {
		return err
	}
	var args []any
	query := "SELECT json_object('position',page.key"
	if activities {
		query += `, 'activities',json((SELECT data->'activities' FROM resources
            WHERE kind='tool_activity' AND id=page.value AND parent_id=?
            AND coalesce(nullif(data->>'agentId',''),parent_id)=parent_id))`
		args = append(args, agent)
	}
	if len(fields) != 0 {
		projection, params := resourceProjection(fields)
		query += `, 'changes',json((SELECT json_group_array(` + projection + ` ORDER BY id)
            FROM resources INDEXED BY conversation_changes
            WHERE kind='file_change' AND parent_id=? AND ` + changeMessage + `=page.value
            AND coalesce(nullif(data->>'agentId',''),parent_id)=parent_id))`
		args = append(args, params...)
		args = append(args, agent)
	}
	query += ") FROM json_each(?) AS page WHERE page.value<>''"
	type details struct {
		Position   int
		Activities []map[string]any
		Changes    []map[string]any
	}
	rows, err := queryResourceRows[details](context.Background(), i, query, append(args, string(keys))...)
	if err != nil {
		return err
	}
	for _, row := range rows {
		m := messages[row.Position]
		if activities {
			m["activities"] = row.Activities
		}
		if len(row.Changes) > 0 {
			m["change"], m["changes"] = row.Changes[0], row.Changes
		}
	}
	return nil
}
