package datastore

import "context"

// Keep active work and a recent terminal sample. Command bodies and diagnostics
// are available by job ID without materializing years of completed shell output.
func (i *Instance) GoalReviewJobs(ctx context.Context, agentID string, limit int) ([]map[string]any, error) {
	return queryHistoryRows[map[string]any](ctx, i, `
		WITH recent AS MATERIALIZED (
			SELECT id FROM resources WHERE kind='job' AND parent_id=?
			ORDER BY created_at DESC,id DESC LIMIT ?
		)
		SELECT json_object(
			'id',jobs.id,'status',jobs.data->>'status','machineId',jobs.data->>'machineId',
			'command',substr(jobs.data->>'command',1,480),'error',substr(jobs.data->>'error',1,800),
			'preview',json(CASE WHEN length(jobs.data->>'command')>480 OR length(jobs.data->>'error')>800
				THEN 'true' ELSE 'false' END)
		)
		FROM resources jobs WHERE jobs.kind='job' AND jobs.parent_id=?
		AND (jobs.id IN (SELECT id FROM recent) OR jobs.data->>'status' IN ('running','stopping'))
		ORDER BY jobs.created_at,jobs.id`, agentID, limit, agentID)
}
