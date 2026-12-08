package agent

type subagentSpawn struct {
	id          string
	text        string
	fingerprint string
	agentType   string
	fork        []map[string]any
}
