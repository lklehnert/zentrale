package datastore

import "errors"

// ListStatusFields filters before projection/pagination so opening a chat never
// transfers old answered questions or completed job output to the application.
// All selectors and JSON field paths are bound parameters, not SQL fragments.
func (i *Instance) ListStatusFields(kind, parentID, status string, limit, offset int, fields []string) ([]map[string]any, error) {
	if i == nil || i.Closed() {
		return nil, errClosed
	}
	if limit <= 0 || limit > 500 {
		limit = 100
	}
	if offset < 0 {
		return nil, errors.New("negative offset")
	}
	projection, args := resourceProjection(fields)
	from := ` FROM ` + tableFor(kind) + ` WHERE `
	if kind == "job" && (status == "running" || status == "waiting") {
		// Active jobs already have a partial index for startup recovery.
		from = ` FROM work_queue INDEXED BY resource_recovery WHERE ` + recoveryResources + ` AND `
	}
	query := `SELECT ` + projection + from + `kind=? AND parent_id=? AND json_extract(data,'$.status')=? ORDER BY created_at,id LIMIT ? OFFSET ?`
	args = append(args, kind, parentID, status, limit, offset)
	return i.queryResources(query, args...)
}
