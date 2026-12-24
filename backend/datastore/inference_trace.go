package datastore

func (i *Instance) RecentInferenceTraces(agentID string, limit, offset int) ([]map[string]any, error) {
	return i.queryResources(`SELECT data FROM resources WHERE kind='inference_trace' AND parent_id=? ORDER BY created_at DESC,id DESC LIMIT ? OFFSET ?`,
		agentID, max(1, min(100, limit)), max(0, offset))
}
