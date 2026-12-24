package codextest

import (
	"os"
	"path/filepath"
	"testing"
)

// RedPill stands in for the local SDK process. The fixture never contacts
// a remote provider and uses only synthetic input.
func RedPill(t *testing.T, private bool) func(string) {
	t.Helper()
	Require(t)
	dir := t.TempDir()
	t.Setenv("ZENTRALE_INFERENCE_DIR", dir)
	// Force the SDK to wait for the transient display before it may return
	// the verified result. An EOF-buffered implementation would deadlock.
	t.Setenv("PATH", dir+":"+os.Getenv("PATH"))
	err := os.WriteFile(filepath.Join(dir, "node"), []byte(`#!/usr/bin/env python3
import json, pathlib, sys, time
body = json.load(sys.stdin)["body"]
assert body["stream"]
if pathlib.Path(__file__).with_name("private").exists():
    assert not body.get("tools")
else:
    assert any(t["function"]["name"] == "attachment_read" for t in body["tools"])
print(json.dumps({"preview":"provisional"}), flush=True)
ready = pathlib.Path(__file__).with_name("seen")
for i in range(200):
    if ready.exists(): break
    time.sleep(0.01)
assert ready.exists()
json.dump({"status":200,"result":{"choices":[{"message":{"content":"verified result"}}]}}, sys.stdout)
`), 0700)
	if err != nil {
		t.Fatal(err)
	}

	if private {
		if err := os.WriteFile(filepath.Join(dir, "private"), nil, 0600); err != nil {
			t.Fatal(err)
		}
	}
	return func(text string) {
		if text != "provisional" || os.WriteFile(filepath.Join(dir, "seen"), nil, 0600) != nil {
			t.Error("unexpected preview")
		}
	}
}
