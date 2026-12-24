package codexproxy

import "context"

type webProvider uint8

const (
	webFallback webProvider = iota
	webOpenAIResponses
	webCodexSearch
	webOpenRouter
)

// A worker only gets a local capability, never a Provider, its upstream
// address, its credentials or an arbitrary executable/environment.
type launch struct {
	Version                                    string
	Directory, HistoryDirectory, Relay         string
	ModelID, ReviewerModelID                   string
	Side, DisableGoals, HistoryOnly, Temporary bool
	Web                                        webProvider
	Websocket, Buffered                        bool
	Token, MCPKey                              string
	MCPServers                                 []string
	Bridge                                     string
}

// Fail closed during rolling upgrades. A legacy worker would ignore the
// Temporary field and could put a private session on a disk-backed /tmp.
func launchVersion(temporary bool) string {
	if temporary {
		return Version() + "-tmpfs-v1"
	}
	return Version()
}

// History is read in the same isolated worker, without a model or tool capability.
func StartHistory(ctx context.Context, directory string) (*Client, error) {
	return start(ctx, launch{Version: Version(), Directory: directory, HistoryOnly: true})
}
