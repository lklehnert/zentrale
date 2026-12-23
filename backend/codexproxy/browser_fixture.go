//go:build native_test_ssh

package codexproxy

import (
	"os"
)

// The Playwright SSH fixture uses local protocol simulators in one process.
func init() {
	browserFixture = true
	if len(os.Args) == 3 && os.Args[1] == "codex-exec-relay" {
		if err := ConnectRelay(os.Args[2], os.Stdin, os.Stdout); err != nil {
			os.Exit(1)
		}
		os.Exit(0)
	}
}
