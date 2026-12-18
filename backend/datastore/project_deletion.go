package datastore

import (
	"context"
	"database/sql"
	"errors"
	"strings"
	"time"
)

const (
	projectAgents = "kind='agent' AND (parent_id=? OR json_extract(data,'$.projectId')=?)"
	projectVMs    = `(json_extract(data,'$.projectId')=? OR json_extract(data,'$.agentId') IN (
		SELECT id FROM resources WHERE kind='project_deletion_agent' AND parent_id=?))`
	deletionRows  = 128
	deletionBytes = 8 << 20
)

func (i *Instance) ProjectAgentIDs(id string) ([]string, error) {
	return queryProjectIDs(i.readDB().Query("SELECT id FROM resources WHERE "+projectAgents, id, id))
}

func queryProjectIDs(rows *sql.Rows, err error) ([]string, error) {
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var ids []string
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		ids = append(ids, id)
	}
	return ids, rows.Err()
}

// BeginProjectDeletion atomically hides the project and its agents. The renamed
// rows keep their metadata for billing attribution and durable cleanup.
func (i *Instance) BeginProjectDeletion(id string) error {
	return i.beginProjectDeletion(id, false)
}

func (i *Instance) beginProjectDeletion(id string, includeOrphans bool) error {
	if i.Closed() {
		return errClosed
	}
	if id == "" {
		return errors.New("project id is required")
	}
	tx, err := i.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()

	result, err := tx.Exec("UPDATE resources SET kind='project_deletion' WHERE kind='project' AND id=?", id)
	if err != nil {
		return err
	}
	count, err := result.RowsAffected()
	if err != nil {
		return err
	}
	if count == 0 {
		if !includeOrphans {
			return sql.ErrNoRows
		}
		// Offline cleanup can also remove receipts left without a project row.
		if _, err := tx.Exec("INSERT INTO resources(kind,id,data) VALUES ('project_deletion',?,'null') ON CONFLICT DO NOTHING", id); err != nil {
			return err
		}
	}
	if _, err := tx.Exec("UPDATE resources SET kind='project_deletion_agent',parent_id=? WHERE "+projectAgents, id, id, id); err != nil {
		return err
	}
	if err := queueVMRemovals(tx, projectVMs, id, id); err != nil {
		return err
	}
	if _, err := tx.Exec("DELETE FROM resources WHERE kind='microvm' AND "+projectVMs, id, id); err != nil {
		return err
	}
	return tx.Commit()
}

func (i *Instance) ProjectDeletionPending(ctx context.Context, id string) (bool, error) {
	if i.Closed() {
		return false, errClosed
	}
	var pending bool
	err := i.readDB().QueryRowContext(ctx, `SELECT EXISTS(SELECT 1 FROM resources WHERE kind='project_deletion' AND id=?)`, id).Scan(&pending)
	return pending, err
}

func (i *Instance) PendingProjectDeletions(ctx context.Context) ([]string, error) {
	return queryProjectIDs(i.readDB().QueryContext(ctx, "SELECT id FROM resources WHERE kind='project_deletion' ORDER BY created_at,id"))
}

// RemoveProject also drains the cleanup synchronously for offline callers.
func (i *Instance) RemoveProject(id string) error {
	if err := i.beginProjectDeletion(id, true); err != nil {
		return err
	}
	return i.PurgeDeletedProject(context.Background(), id)
}

// PurgeDeletedProject runs only for a committed deletion. Each completed batch
// survives a retry, and no writer lock is held while selecting the next batch.
func (i *Instance) PurgeDeletedProject(ctx context.Context, id string) error {
	pending, err := i.ProjectDeletionPending(ctx, id)
	if err != nil || !pending {
		return err
	}
	agents, err := queryProjectIDs(i.readDB().QueryContext(ctx, `SELECT id FROM resources WHERE kind='project_deletion_agent' AND parent_id=?`, id))
	if err != nil {
		return err
	}
	for _, agentID := range agents {
		if err := i.purgeAgentRows(ctx, agentID); err != nil {
			return err
		}
		if _, err := i.db.ExecContext(ctx, "DELETE FROM resources WHERE kind='project_deletion_agent' AND id=? AND parent_id=?", agentID, id); err != nil {
			return err
		}
	}
	// This also finds legacy or orphaned attachments. Walk the table once
	// outside the writer transaction, then delete just the matching keys.
	if err := i.purgeProjectRows(ctx, "attachment_blobs", "", "project_id=?", "length(bytes)", id, true); err != nil {
		return err
	}
	if err := i.purgeProjectRows(ctx, "resources", "resource_owner", "parent_id=?", "length(CAST(data AS BLOB))", id, false); err != nil {
		return err
	}
	if err := i.purgeProjectRows(ctx, "resources", "resource_project", "json_extract(data,'$.projectId')=?", "length(CAST(data AS BLOB))", id, false); err != nil {
		return err
	}
	_, err = i.db.ExecContext(ctx, "DELETE FROM resources WHERE kind='project_deletion' AND id=?", id)
	return err
}

func (i *Instance) purgeAgentRows(ctx context.Context, agentID string) error {
	if _, err := i.db.ExecContext(ctx, `DELETE FROM credential_records WHERE name IN (?,?)`,
		agentSSHKeyPrefix+agentID+"/hybrid", agentSSHKeyPrefix+agentID+"/compatible"); err != nil {
		return err
	}
	for {
		count, err := detachUsage(ctx, i.db, "(?)", deletionRows, []any{agentID})
		if err != nil {
			return err
		}
		if count < deletionRows {
			break
		}
		if err := yieldProjectDeletion(ctx); err != nil {
			return err
		}
	}
	if err := i.purgeProjectRows(ctx, "attachment_blobs", "", "agent_id=?", "length(bytes)", agentID, false); err != nil {
		return err
	}
	if err := i.purgeProjectRows(ctx, "events", "event_owner", "agent_id=?", "length(CAST(data AS BLOB))", agentID, false); err != nil {
		return err
	}
	if err := i.purgeProjectRows(ctx, "resources", "resource_owner", "parent_id=?", "length(CAST(data AS BLOB))", agentID, false); err != nil {
		return err
	}
	if err := i.purgeProjectRows(ctx, "resources", "resource_agent", "json_extract(data,'$.agentId')=?", "length(CAST(data AS BLOB))", agentID, false); err != nil {
		return err
	}
	return i.removeCodexState(agentID)
}

// The row and byte limits keep a batch of large messages or BLOBs from
// monopolizing SQLite's writer. Always take at least one row.
func (i *Instance) purgeProjectRows(ctx context.Context, table, index, condition, size, owner string, keyset bool) error {
	if table == "resources" {
		condition += " AND kind NOT IN ('usage','agent_deletion','project_deletion','project_deletion_agent')"
	}
	from := table
	if index != "" {
		from += " INDEXED BY " + index
	}
	query := "SELECT rowid," + size + " FROM " + from + " WHERE " + condition
	var last int64
	for {
		args := []any{owner}
		selection := query
		if keyset {
			selection += " AND rowid>? ORDER BY rowid"
			args = append(args, last)
		}
		rows, err := i.readDB().QueryContext(ctx, selection+" LIMIT ?", append(args, deletionRows)...)
		if err != nil {
			return err
		}
		ids, err := projectDeletionBatch(rows)
		if err != nil || len(ids) == 0 {
			return err
		}
		// Recheck ownership in case SQLite recycled a selected rowid.
		query := "DELETE FROM " + table + " NOT INDEXED WHERE rowid IN (" + strings.Repeat("?,", len(ids)-1) + "?) AND " + condition
		if _, err := i.db.ExecContext(ctx, query, append(ids, owner)...); err != nil {
			return err
		}
		last = ids[len(ids)-1].(int64)
		if err := yieldProjectDeletion(ctx); err != nil {
			return err
		}
	}
}

func projectDeletionBatch(rows *sql.Rows) ([]any, error) {
	defer rows.Close()
	var ids []any
	var size int64
	for rows.Next() {
		var rowID, rowSize int64
		if err := rows.Scan(&rowID, &rowSize); err != nil {
			return nil, err
		}
		if len(ids) > 0 && size+rowSize > deletionBytes {
			break
		}
		ids = append(ids, rowID)
		size += rowSize
	}
	return ids, rows.Err()
}

func yieldProjectDeletion(ctx context.Context) error {
	timer := time.NewTimer(5 * time.Millisecond)
	defer timer.Stop()
	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-timer.C:
		return nil
	}
}
