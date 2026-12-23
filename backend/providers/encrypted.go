package providers

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func UsesChatBridge(kind string) bool { return kind == "computecheap" || encryptedProvider(kind) }

func encryptedProvider(kind string) bool {
	switch kind {
	case "redpill", "nearai", "privatemode", "lebrel":
		return true
	}
	return false
}

func confidentialHost(host string) bool {
	switch strings.TrimSuffix(strings.ToLower(host), ".") {
	case "api.redpill.ai", "api.lebrel.ai", "attested.lebrel.ai", "cloud-api.near.ai", "api.privatemode.ai":
		return true
	}
	return false
}

// Each request has its own SDK state. Keys and messages only cross anonymous
// pipes, never argv, the environment, a log, or a network-accessible sidecar.
func encryptedChat(ctx context.Context, config domain.Provider, body json.RawMessage) (map[string]any, int, error) {
	dir := os.Getenv("ZENTRALE_INFERENCE_DIR")
	if dir == "" {
		dir = "/opt/zentrale-inference"
	}
	if !filepath.IsAbs(dir) {
		return nil, 0, errors.New("encrypted inference requires an absolute SDK directory")
	}
	cmd := exec.CommandContext(ctx, "node", filepath.Join(dir, "worker.mjs"))
	if config.Kind == "lebrel" {
		cmd = exec.CommandContext(ctx, filepath.Join(dir, "venv/bin/python"), "-I", filepath.Join(dir, "lebrel.py"))
	}
	cmd.Env = []string{"LANG=C.UTF-8", "HOME=/nonexistent"}
	cmd.WaitDelay = 2 * time.Second
	input, err := json.Marshal(map[string]any{"kind": config.Kind, "apiKey": config.Credential, "body": body})
	if err != nil {
		return nil, 0, err
	}
	cmd.Stdin = bytes.NewReader(input)
	out, err := cmd.StdoutPipe()
	if err != nil {
		return nil, 0, err
	}
	if err = cmd.Start(); err != nil {
		return nil, 0, errors.New("encrypted inference SDK unavailable")
	}
	const limit = 32 << 20
	data, err := io.ReadAll(io.LimitReader(out, limit+1))
	if err != nil || len(data) > limit {
		_ = cmd.Process.Kill()
	}
	waitErr := cmd.Wait()
	var reply struct {
		Result map[string]any
		Status int
	}
	if err != nil || waitErr != nil || len(data) > limit || json.Unmarshal(data, &reply) != nil {
		return nil, 0, errors.New("invalid encrypted inference SDK response")
	}
	if reply.Status >= 400 && reply.Status <= 599 {
		return nil, reply.Status, &HTTPError{Status: reply.Status}
	}
	if reply.Status != 200 || reply.Result["error"] != nil || len(asArray(reply.Result["choices"])) == 0 {
		return nil, 0, errors.New("encrypted inference or attestation failed")
	}
	return reply.Result, 200, nil
}
