package huggingface

import (
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestPublishUsesTheConnectedAccountAndStagedFile(t *testing.T) {
	service := testService(t, func(request *http.Request) (*http.Response, error) {
		return testResponse(request, 200, `{"type":"user","name":"dataset-user"}`), nil
	})
	if _, err := service.Connect(t.Context(), testToken); err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	stage := filepath.Join(dir, "snapshot.csv")
	if err := os.WriteFile(stage, []byte("name,value\nfixture,3\n"), 0600); err != nil {
		t.Fatal(err)
	}

	// Stand in for the pinned Python environment. No requests leave this test.
	if _, ok := os.LookupEnv("PATH"); !ok {
		t.Fatal("Python fixture requires PATH")
	}
	runner := filepath.Join(dir, "fixture-python")
	code := `#!/bin/sh
exec python3 -I -c '
import json, os, sys
from pathlib import Path
params = json.load(sys.stdin)
assert params == {
  "dataset": "dataset-user/data", "revision": "main", "file": "train.csv",
  "message": "Add dataset file", "create_private": True, "token": "` + testToken + `",
}
assert "HF_TOKEN" not in os.environ
assert Path(sys.argv[1]).read_bytes() == b"name,value\nfixture,3\n"
print("a" * 40)
' "$4"
`
	if err := os.WriteFile(runner, []byte(code), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("ZENTRALE_HF_PYTHON", runner)
	input := DatasetPublish{
		DatasetFileRef: DatasetFileRef{Dataset: "dataset-user/data", File: "train.csv"}, CreatePrivate: true,
	}
	if _, err := service.Publish(t.Context(), input, "different-review-account", stage); err == nil {
		t.Fatal("the approved account must match the connected account")
	}
	receipt, err := service.Publish(t.Context(), input, "dataset-user", stage)
	if err != nil || receipt != origin+"/datasets/dataset-user/data/commit/"+strings.Repeat("a", 40) {
		t.Fatal("unexpected upload receipt", receipt, err)
	}
}
