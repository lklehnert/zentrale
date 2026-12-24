//go:build native_test_ssh

package codexproxy

// The Playwright SSH fixture uses local protocol simulators in one process.
func init() {
	browserFixture = true
}
