package agent

import (
	"testing"
)

func TestDecodeFileResultOnlyHandlesPrivateErrorProtocol(t *testing.T) {
	for _, input := range []string{
		`{"_toolError":{"code":"ENOENT","message":"path not found: missing.txt"}}`,
		`{"_toolError":null}`, `{"_toolError":{}}`,
		`{"_toolError":{"code":"ENOENT","message":"missing"},"written":true}`,
		`null`, "Traceback: unexpected internal bug",
	} {
		if result, err := decodeFileResult(input); err == nil || result != nil {
			t.Fatalf("failure became success: %q: %v, %v", input, result, err)
		}
	}
	result, err := decodeFileResult(`{"content":"Traceback: this is file content","written":true}`)
	if err != nil || result["content"] != "Traceback: this is file content" {
		t.Fatal("ordinary contents were filtered", result, err)
	}
}
