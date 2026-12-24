package datastore

import "github.com/lklehnert/zentrale/domain"

// Aggregate in SQLite. totals must include the entire history, regardless of the
// batch currently displayed in the browser.
func (instance *Instance) UsageSummary(agentID string) (domain.UsageSummary, error) {
	var result domain.UsageSummary

	if instance == nil || instance.Closed() {
		return result, errClosed
	}

	err := instance.readDB().QueryRow(`SELECT
        coalesce(sum((data->>'inputTokens')),0),
        coalesce(sum((data->>'outputTokens')),0),
        coalesce(sum((data->>'cachedTokens')),0),
        coalesce(sum((data->>'inputTokens')) FILTER (WHERE (data->>'tokensKnown') AND (data->>'cacheReadKnown')),0),
        coalesce(sum((data->>'cachedTokens')) FILTER (WHERE (data->>'tokensKnown') AND (data->>'cacheReadKnown')),0),
        coalesce(sum((data->>'cacheWriteTokens')),0),
        count(*) FILTER (WHERE NOT coalesce((data->>'tokensKnown'),false)),
        count(*) FILTER (WHERE NOT coalesce((data->>'cacheWriteKnown'),false)),
        coalesce(sum((data->>'realCost')),0),
        coalesce(sum((data->>'fictionalCost')),0),
        coalesce(max((data->>'estimated')),false),
        count(*) FILTER (WHERE NOT coalesce((data->>'costKnown'),false)),
        count(*)
        FROM usage_ledger WHERE kind='usage' AND parent_id=?`, agentID).Scan(
		&result.InputTokens,
		&result.OutputTokens,
		&result.CachedTokens,
		&result.CacheInputTokens,
		&result.CacheReadTokens,
		&result.CacheWriteTokens,
		&result.UnknownTokenCounts,
		&result.UnknownCacheWrites,
		&result.RealCost,
		&result.FictionalCost,
		&result.Estimated,
		&result.UnknownPrices,
		&result.RequestCount,
	)

	return result, err
}

func (instance *Instance) RecentMessages(agentID string, limit int) ([]map[string]any, error) {
	return instance.MessagesBefore(agentID, limit, "")
}

// MessagesBefore uses a stable message cursor so new output cannot shift
// already loaded scrollback pages, unlike descending OFFSET pagination.
func (instance *Instance) MessagesBefore(agentID string, limit int, beforeID string) ([]map[string]any, error) {
	if instance == nil || instance.Closed() {
		return nil, errClosed
	}

	if limit < 1 || limit > 100 {
		limit = 100
	}

	query := `SELECT data FROM transcript WHERE kind='message' AND parent_id=? ORDER BY created_at DESC,id DESC LIMIT ?`
	args := []any{agentID, limit}
	if beforeID != "" {
		query = `WITH anchor AS (SELECT created_at,id FROM transcript WHERE kind='message' AND parent_id=? AND id=?)
		SELECT r.data FROM transcript r, anchor a WHERE r.kind='message' AND r.parent_id=?
		AND (r.created_at<a.created_at OR (r.created_at=a.created_at AND r.id<a.id))
		ORDER BY r.created_at DESC,r.id DESC LIMIT ?`
		args = []any{agentID, beforeID, agentID, limit}
	}
	return instance.queryResources(query, args...)
}
