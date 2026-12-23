package providers

import (
	"bufio"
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
	var result map[string]any
	status, err := runInferenceSDK(ctx, config.Kind, config.Credential, body, 32<<20, &result)
	if err != nil {
		return nil, status, err
	}
	if result["error"] != nil || len(asArray(result["choices"])) == 0 {
		return nil, 0, errors.New("invalid encrypted inference response")
	}
	return result, status, nil
}

type TinfoilWebResult struct {
	URL, Title, Content string
	Truncated           bool
}

// TinfoilWeb uses the same private SDK pipe, pinned to the web-search enclave.
// The model provider and conversation history are never part of this call.
func TinfoilWeb(ctx context.Context, key, tool string, args map[string]any) ([]TinfoilWebResult, error) {
	if key == "" || (tool != "search" && tool != "fetch") {
		return nil, errors.New("invalid Tinfoil web request")
	}
	var result struct {
		Results []TinfoilWebResult
		Error   any
	}
	_, err := runInferenceSDK(ctx, "tinfoil-web", key, map[string]any{"name": tool, "arguments": args}, 2<<20, &result)
	if err != nil || result.Error != nil || result.Results == nil {
		return nil, errors.New("Tinfoil web request failed. Check the API key, attestation and safety filters.")
	}
	return result.Results, nil
}

func runInferenceSDK(ctx context.Context, kind, apiKey string, body any, limit int64, destination any) (int, error) {
	dir := os.Getenv("ZENTRALE_INFERENCE_DIR")
	if dir == "" {
		dir = "/opt/zentrale-inference"
	}
	if !filepath.IsAbs(dir) {
		return 0, errors.New("encrypted inference requires an absolute SDK directory")
	}
	cmd := exec.CommandContext(ctx, "node", filepath.Join(dir, "worker.mjs"))
	if kind == "lebrel" {
		cmd = exec.CommandContext(ctx, filepath.Join(dir, "venv/bin/python"), "-I", filepath.Join(dir, "lebrel.py"))
	}
	cmd.Env = []string{"LANG=C.UTF-8", "HOME=/nonexistent"}
	cmd.WaitDelay = 2 * time.Second
	input, err := json.Marshal(map[string]any{"kind": kind, "apiKey": apiKey, "body": body})
	if err != nil {
		return 0, err
	}
	cmd.Stdin = bytes.NewReader(input)
	out, err := cmd.StdoutPipe()
	if err != nil {
		return 0, err
	}
	if err = cmd.Start(); err != nil {
		return 0, errors.New("encrypted inference SDK unavailable")
	}
	data, err := readSDKReply(out, limit, chatPreview(ctx, kind))
	if err != nil || int64(len(data)) > limit {
		_ = cmd.Process.Kill()
	}
	waitErr := cmd.Wait()
	reply := struct {
		Result any
		Status int
	}{Result: destination}
	if err != nil || waitErr != nil || int64(len(data)) > limit || json.Unmarshal(data, &reply) != nil {
		return 0, errors.New("invalid encrypted inference SDK response")
	}
	if reply.Status >= 400 && reply.Status <= 599 {
		return reply.Status, &HTTPError{Status: reply.Status}
	}
	if reply.Status != 200 || reply.Result == nil {
		return 0, errors.New("encrypted inference or attestation failed")
	}
	return 200, nil
}

// Only the final, EOF-terminated record is a result. Preview lines are
// bounded independently and cannot supply status, tool calls or usage.
func readSDKReply(out io.Reader, limit int64, preview func(string)) ([]byte, error) {
	if preview == nil {
		return io.ReadAll(io.LimitReader(out, limit+1))
	}
	source := &io.LimitedReader{R: out, N: 2*limit + 1}
	reader := bufio.NewReader(source)
	var previewBytes int64
	for {
		line, err := reader.ReadBytes('\n')
		if err == io.EOF && source.N > 0 && len(line) > 0 {
			return line, nil
		}
		previewBytes += int64(len(line))
		var frame struct{ Preview string }
		if err != nil || previewBytes > limit || json.Unmarshal(line, &frame) != nil || frame.Preview == "" {
			return nil, errors.New("invalid inference preview")
		}
		preview(frame.Preview)
	}
}
