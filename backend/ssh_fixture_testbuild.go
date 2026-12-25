//go:build native_test_ssh

package main

import (
	"github.com/lklehnert/zentrale/agent"
	"github.com/lklehnert/zentrale/domain"
)

// Only the browser fixture build uses protocol-simulating SSH servers. Normal
// binaries always use the reconnectable daemon; errors never select this path.
func configureSyntheticSSHFixtures(engine *agent.Engine, path string) {
	engine.Remote.Connector.NativeSessionsForTests = true
	if path != ":memory:" {
		return
	}
	// Playwright edits already imported directories. It uses the same
	// update-only mutations as the shipping server, even for an administrator.
	for _, id := range []string{"editor-history", "git-history", "move-history", "commit-identity-project", "jump-history"} {
		if err := engine.Store.Save("project", id, "", domain.Project{ID: id, Name: id, OwnerID: domain.InitialUserID}); err != nil {
			panic(err)
		}
	}
}
