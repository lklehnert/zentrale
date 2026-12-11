package codexproxy

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/domain"
)

func TestMain(m *testing.M) {
	if len(os.Args) == 3 && os.Args[1] == "codex-exec-relay" {
		if os.Getenv("ZENTRALE_CODEX_PROVIDER_KEY") != "" {
			os.Exit(92)
		}
		if err := ConnectRelay(os.Args[2], os.Stdin, os.Stdout); err != nil {
			os.Exit(93)
		}
		os.Exit(0)
	}
	os.Exit(m.Run())
}

type fixtureExecutor struct {
	io.Reader
	input  io.WriteCloser
	cancel context.CancelFunc
}

func (e fixtureExecutor) Write(data []byte) (int, error) { return e.input.Write(data) }
func (e fixtureExecutor) CloseWrite() error              { return e.input.Close() }
func (e fixtureExecutor) Close() error {
	e.cancel()
	return e.CloseWrite()
}

func startFixtureExecutor(t *testing.T, ctx context.Context, binary, guest string) string {
	t.Helper()
	guestContext, stopGuest := context.WithCancel(ctx)
	t.Cleanup(stopGuest)
	command := exec.CommandContext(guestContext, binary, "exec-server", "--listen", "stdio")
	command.Dir = guest
	command.Env = []string{"PATH=" + os.Getenv("PATH"), "HOME=" + guest, "CODEX_HOME=" + guest}
	stdin, err := command.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	stdout, err := command.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := command.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { stopGuest(); _ = command.Wait() })
	address, closeRelay, err := Relay(ctx, fixtureExecutor{Reader: stdout, input: stdin, cancel: stopGuest})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(closeRelay)
	return address
}

func TestCodexRoutesFileReadsAndCommandsToCredentialFreeExecutor(t *testing.T) {
	if os.Getenv("ZENTRALE_CODEX_INTEGRATION") == "" {
		t.Skip("requires the pinned Codex binary and loopback HTTP")
	}
	for _, tc := range []struct {
		name     string
		model    string
		codeMode bool
		side     bool
	}{
		{name: "shell", model: "gpt-5.5"},
		{name: "code_mode", model: "gpt-5.6-sol", codeMode: true},
		{name: "side_fork", model: "gpt-5.5", side: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			testCodexRelay(t, tc.model, tc.codeMode, tc.side)
		})
	}
}

func testCodexRelay(t *testing.T, model string, codeMode, side bool) {
	t.Helper()
	binary, err := exec.LookPath("codex")
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("ZENTRALE_CODEX_BINARY", binary)
	ctx, cancel := context.WithTimeout(t.Context(), 30*time.Second)
	defer cancel()

	const key = "test-provider-key-stays-on-zentrale"
	const marker = "remote-only-file-marker"
	guest := t.TempDir()
	if err := os.WriteFile(filepath.Join(guest, "value.txt"), []byte(marker+"\n"), 0600); err != nil {
		t.Fatal(err)
	}
	address := startFixtureExecutor(t, ctx, binary, guest)

	var modelCalls atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/v1/responses" || r.Header.Get("Authorization") != "Bearer "+key {
			http.Error(w, "unexpected fixture request", http.StatusBadRequest)
			return
		}
		var request struct{ Input json.RawMessage }
		if err := json.NewDecoder(r.Body).Decode(&request); err != nil {
			t.Error(err)
			http.Error(w, "invalid fixture request", http.StatusBadRequest)
			return
		}
		if strings.Contains(string(request.Input), key) {
			t.Error("provider credential entered model or tool context")
		}
		call := modelCalls.Add(1)
		var item map[string]any
		switch {
		case side && call == 1:
			item = map[string]any{
				"type": "message", "role": "assistant",
				"content": []map[string]string{{"type": "output_text", "text": "Parent history marker."}},
			}
		case call == 1 || side && call == 2:
			if side && (!strings.Contains(string(request.Input), "Parent history marker.") ||
				!strings.Contains(string(request.Input), "Side conversation boundary.")) {
				t.Error("the side fork lost its history or side boundary")
			}
			arguments, _ := json.Marshal(map[string]any{
				"cmd":   `test -z "$ZENTRALE_CODEX_PROVIDER_KEY" && cat value.txt`,
				"login": false,
			})
			item = map[string]any{"type": "function_call", "name": "exec_command",
				"call_id": "relay-read", "arguments": string(arguments)}
			if codeMode {
				item = map[string]any{"type": "custom_tool_call", "name": "exec", "call_id": "relay-read",
					"input": "text(await tools.exec_command(" + string(arguments) + "));"}
			}
		default:
			if !strings.Contains(string(request.Input), marker) {
				t.Errorf("Codex did not read the fixture file (missing host: %t)", strings.Contains(string(request.Input), "codex-code-mode-host"))
			}
			item = map[string]any{
				"type": "message", "id": "relay-result", "role": "assistant",
				"content": []map[string]string{{"type": "output_text", "text": "Read completed."}},
			}
		}
		responseID := fmt.Sprintf("relay-response-%d", call)
		events := []map[string]any{
			{"type": "response.created", "response": map[string]string{"id": responseID}},
			{"type": "response.output_item.done", "item": item},
			{"type": "response.completed", "response": map[string]any{
				"id": responseID, "usage": map[string]int{"input_tokens": 10, "output_tokens": 5, "total_tokens": 15},
			}},
		}
		w.Header().Set("Content-Type", "text/event-stream")
		for _, event := range events {
			data, _ := json.Marshal(event)
			fmt.Fprintf(w, "data: %s\n\n", data)
		}
	}))
	defer server.Close()

	config := Session{
		Directory: t.TempDir(), CacheKey: "test", Model: domain.LanguageModel{ID: model},
		Provider: domain.Provider{Kind: "openai", BaseURL: server.URL + "/v1", Credential: key},
	}
	var parentID string
	if side {
		parent, err := StartSession(ctx, config)
		if err != nil {
			t.Fatal(err)
		}
		defer parent.Close()
		var thread struct{ Thread struct{ ID string } }
		if err := parent.Call(ctx, "thread/start", map[string]any{"environments": []string{}}, &thread); err != nil {
			t.Fatal(err)
		}
		parentID = thread.Thread.ID
		if err := parent.Turn(ctx, parentID, map[string]any{
			"input": []map[string]string{{"type": "text", "text": "Record the parent history."}},
		}, func(_ context.Context, message Message) error { return parent.Reject(message) }); err != nil {
			t.Fatal(err)
		}
		config.HistoryDirectory, config.Directory = config.Directory, t.TempDir()
	}
	config.Relay, config.Side = address, side
	client, err := StartSession(ctx, config)
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	var thread struct{ Thread struct{ ID string } }
	if side {
		thread.Thread.ID, err = OpenSide(ctx, client, parentID, guest, nil, 1024)
	} else {
		err = client.Call(ctx, "thread/start", map[string]any{"cwd": guest, "environments": VMEnvironments(guest)}, &thread)
	}
	if err != nil {
		t.Fatal(err)
	}
	if err := client.Turn(ctx, thread.Thread.ID, map[string]any{
		"input":         []map[string]string{{"type": "text", "text": "Read the fixture file."}},
		"cwd":           guest,
		"environments":  VMEnvironments(guest),
		"sandboxPolicy": map[string]string{"type": "externalSandbox", "networkAccess": "restricted"},
	}, func(_ context.Context, message Message) error {
		return client.Reject(message)
	}); err != nil {
		t.Fatal(err)
	}
	wantCalls := int32(2)
	if side {
		wantCalls++
	}
	if modelCalls.Load() != wantCalls {
		t.Fatalf("want %d model calls, got %d", wantCalls, modelCalls.Load())
	}
}
