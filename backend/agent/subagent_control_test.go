package agent

import (
	"testing"
	"time"
)

func awaitSubagentWatch(t *testing.T, engine *Engine, childID string) {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		engine.mu.Lock()
		registered := len(engine.subagentWatches[childID]) > 0
		engine.mu.Unlock()
		if registered {
			return
		}
		time.Sleep(time.Millisecond)
	}
	t.Fatal("wait did not subscribe to child status")
}
