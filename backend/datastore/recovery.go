package datastore

const unfinishedWorkQuery = `SELECT json_object('id',id,'status',state)
    FROM work_queue INDEXED BY resource_recovery WHERE recoverable=1 AND kind=? AND state IN ('running','waiting')
    ORDER BY created_at,id`

// UnfinishedWork returns identities for the agent and job recovery passes.
func (i *Instance) UnfinishedWork(kind string) ([]map[string]any, error) {
	if kind == "agent" {
		return i.queryResources(`SELECT json_object('id',id,'status',state) FROM conversations
            WHERE kind='agent' AND state IN ('running','waiting') ORDER BY created_at,id`)
	}
	return i.queryResources(unfinishedWorkQuery, kind)
}

// InterruptJob changes only a job still awaiting recovery. A retiring worker
// may have committed a final result after the startup query selected it.
func (i *Instance) InterruptJob(id string) error {
	if i == nil || i.Closed() {
		return errClosed
	}
	_, err := i.db.Exec(`UPDATE work_queue SET data=json_set(data,'$.status','interrupted','$.error','service restarted')
	    WHERE kind='job' AND id=? AND recoverable=1`, id)
	return err
}

const agentsForRecoveryQuery = `SELECT json_object(
        'id',agent.id,'projectId',json_extract(agent.data,'$.projectId'),'status',agent.state)
    FROM (
        SELECT id AS agent_id FROM conversations WHERE kind='agent' AND state IN ('running','waiting','interrupted')
        UNION
        SELECT CASE WHEN kind='agent_input' THEN parent_id ELSE id END AS agent_id
        FROM work_queue INDEXED BY resource_recovery
        WHERE recoverable=1 AND kind IN ('agent_input','goal','agent_stop')
    ) candidate
    JOIN conversations agent ON agent.kind='agent' AND agent.id=candidate.agent_id
    WHERE agent.role='main' AND coalesce(agent.data->>'parentId','')=''
    ORDER BY agent.created_at,agent.id`

// AgentsForRecovery includes persisted stop records even when their agents
// have no open input, so later notifications respect the explicit stop.
func (i *Instance) AgentsForRecovery() ([]map[string]any, error) {
	return i.queryResources(agentsForRecoveryQuery)
}
