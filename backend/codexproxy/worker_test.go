package codexproxy

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/codextest"
)

// An external worker sees only this directory, mounted at the same path.
func testChatHome(t *testing.T) string {
	t.Helper()
	if os.Getenv(WorkerSocketEnv) == "" {
		return t.TempDir()
	}
	var id [32]byte
	rand.Read(id[:])
	home := filepath.Join(socketDirectory(), hex.EncodeToString(id[:]))
	if err := os.Mkdir(home, 0700); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if err := os.RemoveAll(home); err != nil {
			t.Error(err)
		}
	})
	return home
}

func TestWorkerUnavailableNeverExecutesLocally(t *testing.T) {
	dir, err := os.MkdirTemp("", "offline-")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(dir)
	t.Setenv(WorkerSocketEnv, filepath.Join(dir, "missing"))
	t.Setenv("ZENTRALE_CODEX_INTEGRATION", "1")
	t.Setenv("ZENTRALE_CODEX_BINARY", "never-execute-this")
	session := Session{Provider: domain.Provider{Kind: "openai"}, Model: domain.LanguageModel{ID: "test"}, Directory: t.TempDir()}
	if _, err := StartSession(t.Context(), session); err == nil || !strings.Contains(err.Error(), "worker unavailable") {
		t.Fatal(err)
	}
	if _, err := StartHistory(t.Context(), session.Directory); err == nil || !strings.Contains(err.Error(), "worker unavailable") {
		t.Fatal(err)
	}
	if entries, err := os.ReadDir(socketDirectory()); err != nil || len(entries) != 0 {
		t.Fatal("leaked session socket", entries, err)
	}
}

func TestWorkerRejectsOutOfScopeLaunches(t *testing.T) {
	root := "/data/zentrale.sqlite.codex"
	valid := launch{Version: Version(), Directory: filepath.Join(root, strings.Repeat("a", 64)), Token: "local", Bridge: filepath.Join(root, ".api-test"), Relay: filepath.Join(root, ".vm-test", "stdio")}
	if err := valid.validate(root); err != nil {
		t.Fatal(err)
	}
	for _, change := range []func(*launch){
		func(s *launch) { s.Version = "wrong" },
		func(s *launch) { s.Directory = "/data" },
		func(s *launch) { s.HistoryDirectory = "/tmp" },
		func(s *launch) { s.Bridge = "/tmp/.api-test" },
		func(s *launch) { s.Bridge = root + "/.api-foo/../.worker.sock" },
		func(s *launch) { s.Relay = "/var/run/docker.sock" },
		func(s *launch) { s.HistoryOnly = true },
		func(s *launch) { s.Side = true },
	} {
		other := valid
		change(&other)
		if other.validate(root) == nil {
			t.Errorf("accepted invalid worker request: %+v", other)
		}
	}
}

func TestWorkerProviderAndHistory(t *testing.T) {
	codextest.Require(t)
	for _, transport := range []string{"http", "websocket"} {
		t.Run(transport, func(t *testing.T) {
			ctx, cancel := context.WithTimeout(t.Context(), 25*time.Second)
			defer cancel()
			var calls atomic.Int32
			upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				if r.URL.Path != "/v1/responses" || r.Header.Get("Authorization") != "Bearer upstream-access" || r.Header.Get("ChatGPT-Account-Id") != "upstream-account" {
					t.Error("wrong upstream request", r.URL.Path)
					http.Error(w, "bad request", 400)
					return
				}
				var conn *websocket.Conn
				if transport == "websocket" {
					if !websocket.IsWebSocketUpgrade(r) {
						t.Error("expected a WebSocket upgrade")
						http.Error(w, "upgrade required", 400)
						return
					}
					var err error
					conn, err = (&websocket.Upgrader{}).Upgrade(w, r, nil)
					if err != nil {
						t.Error(err)
						return
					}
					defer conn.Close()
					_ = conn.SetReadDeadline(time.Now().Add(10 * time.Second))
				} else {
					w.Header().Set("Content-Type", "text/event-stream")
				}
				for {
					var data []byte
					var err error
					if conn != nil {
						_, data, err = conn.ReadMessage()
					} else {
						data, err = io.ReadAll(r.Body)
					}
					if err != nil {
						return
					}
					var req wireObject
					if json.Unmarshal(data, &req) != nil {
						t.Error("bad model payload")
						return
					}
					if req["generate"] != false {
						if !strings.Contains(string(data), "synthetic question") {
							t.Error("missing input")
						}
						calls.Add(1)
					}
					events := []string{
						`{"type":"response.created","response":{"id":"fixture"}}`,
						`{"type":"response.output_item.done","item":{"type":"message","id":"msg","role":"assistant","content":[{"type":"output_text","text":"synthetic answer"}]}}`,
						`{"type":"response.completed","response":{"id":"fixture","usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}}`,
					}
					for _, event := range events {
						if conn != nil {
							if conn.WriteMessage(websocket.TextMessage, []byte(event)) != nil {
								return
							}
						} else {
							fmt.Fprintf(w, "data: %s\n\n", event)
						}
					}
					if conn == nil {
						return
					}
				}
			}))
			defer upstream.Close()
			home := testChatHome(t)
			s := Session{Directory: home, Model: domain.LanguageModel{ID: "gpt-5.5"}, Provider: domain.Provider{
				Kind: "openai", BaseURL: upstream.URL + "/v1", AuthMode: "device", ResponsesTransport: transport, OAuth: &domain.OAuthTokens{AccountID: "upstream-account", AccessToken: "upstream-access"},
			}}
			client, err := StartSession(ctx, s)
			if err != nil {
				t.Fatal(err)
			}
			var thread struct{ Thread struct{ ID string } }
			func() {
				defer client.Close()
				config, err := os.ReadFile(filepath.Join(home, "config.toml"))
				if err != nil || strings.Contains(string(config), "upstream-") || strings.Contains(string(config), upstream.URL) || !strings.Contains(string(config), "plugins = false") {
					t.Fatal("unexpected configuration", err)
				}
				if err := client.Call(ctx, "thread/start", wireObject{"environments": []string{}}, &thread); err != nil {
					t.Fatal(err)
				}
				if err := client.Turn(ctx, thread.Thread.ID, wireObject{"input": []wireObject{{"type": "text", "text": "synthetic question"}}}, func(_ context.Context, m Message) error { return client.Reject(m) }); err != nil {
					t.Fatal(err)
				}
			}()
			history, err := StartHistory(ctx, home)
			if err != nil {
				t.Fatal(err)
			}
			defer history.Close()
			var saved json.RawMessage
			if err := history.Call(ctx, "thread/read", wireObject{"threadId": thread.Thread.ID, "includeTurns": true}, &saved); err != nil || !strings.Contains(string(saved), "synthetic answer") {
				t.Fatal("thread history unavailable", err)
			}
			if calls.Load() != 1 {
				t.Fatal("unexpected number of provider calls", calls.Load())
			}
		})
	}
}

// Exercise the actual standalone search tool, including the wire path and the
// copy of user input Codex would otherwise send to the search endpoint.
func TestWorkerSearchOmitsConversation(t *testing.T) {
	codextest.Require(t)
	ctx, cancel := context.WithTimeout(t.Context(), 25*time.Second)
	defer cancel()
	var responses, searches atomic.Int32
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		data, err := io.ReadAll(r.Body)
		if err != nil || r.Method != "POST" || r.Header.Get("Authorization") != "Bearer upstream" {
			t.Error("invalid provider request", err)
			http.Error(w, "bad request", 400)
			return
		}
		switch r.URL.Path {
		case "/codex/alpha/search":
			searches.Add(1)
			var search struct {
				Input    []any
				Commands struct {
					Queries []struct{ Q string } `json:"search_query"`
				}
			}
			if json.Unmarshal(data, &search) != nil || search.Input == nil || len(search.Input) != 0 ||
				strings.Contains(string(data), "synthetic secret") || len(search.Commands.Queries) != 1 || search.Commands.Queries[0].Q != "weather" {
				t.Error("expected only the search command without conversation content")
			}
			w.Header().Set("Content-Type", "application/json")
			fmt.Fprint(w, `{"output":"search-result"}`)
		case "/codex/responses":
			w.Header().Set("Content-Type", "text/event-stream")
			event := func(data string) { fmt.Fprintf(w, "data: %s\n\n", data) }
			event(`{"type":"response.created","response":{"id":"fixture"}}`)
			if responses.Add(1) == 1 {
				if !strings.Contains(string(data), "synthetic secret") {
					t.Error("expected conversation at model endpoint")
				}
				event(`{"type":"response.output_item.done","item":{"type":"function_call","name":"run","namespace":"web","arguments":"{\"search_query\":[{\"q\":\"weather\"}]}","call_id":"web1"}}`)
			} else {
				if !strings.Contains(string(data), "search-result") {
					t.Error("missing search result")
				}
				event(`{"type":"response.output_item.done","item":{"type":"message","id":"msg","role":"assistant","content":[{"type":"output_text","text":"done"}]}}`)
			}
			event(`{"type":"response.completed","response":{"id":"fixture","usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}}`)
		default:
			t.Error("unexpected upstream route", r.URL)
			http.NotFound(w, r)
		}
	}))
	defer upstream.Close()
	target, err := url.Parse(upstream.URL + "/codex")
	if err != nil {
		t.Fatal(err)
	}
	s := Session{EnableWeb: true, Provider: domain.Provider{
		Kind: "openai", AuthMode: "device", ResponsesTransport: "http", OAuth: &domain.OAuthTokens{AccessToken: "upstream"},
	}}
	spec := launch{Version: Version(), Directory: testChatHome(t), ModelID: "gpt-5.5", Web: s.webProvider(), Token: rand.Text()}
	stop, err := serveSessionSocket(ctx, &spec, responsesHandler(target, s, spec.Token, http.DefaultTransport))
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	client, err := start(ctx, spec)
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	var thread struct{ Thread struct{ ID string } }
	if err := client.Call(ctx, "thread/start", wireObject{"environments": []string{}}, &thread); err != nil {
		t.Fatal(err)
	}
	if err := client.Turn(ctx, thread.Thread.ID, wireObject{"input": []wireObject{{"type": "text", "text": "synthetic secret"}}}, func(_ context.Context, m Message) error { return client.Reject(m) }); err != nil {
		t.Fatal(err)
	}
	if searches.Load() != 1 || responses.Load() != 2 {
		t.Fatal("unexpected number of provider calls", searches.Load(), responses.Load())
	}
}

func TestWorkerBridgeLimitsDestinationsAndCredentials(t *testing.T) {
	var models, tools atomic.Int32
	upstream := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		models.Add(1)
		if r.URL.Path != "/v1/responses" || r.Header.Get("Authorization") != "Bearer upstream" ||
			r.Header.Get("Cookie") != "" || r.Header.Get("ChatGPT-Account-Id") != "" || r.Header.Get("X-Session-Id") != "bound" {
			t.Error("untrusted request changed routing or credentials")
		}
		http.Redirect(w, r, "/another-destination", http.StatusTemporaryRedirect)
	}))
	defer upstream.Close()
	s := Session{
		Provider: domain.Provider{Kind: "openai", BaseURL: upstream.URL + "/v1", Credential: "upstream"},
		CacheKey: "bound", MCPServers: []string{"workspace"},
		MCPHandler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			tools.Add(1)
			if r.URL.Path != "/workspace" || r.Header.Get("Authorization") != "" {
				t.Error("tool received wrong path or credentials")
			}
			w.WriteHeader(http.StatusNoContent)
		}),
	}
	var spec launch
	stop, err := serveSession(t.Context(), s, &spec)
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	endpoint, err := forwardSession(t.Context(), spec.Bridge)
	if err != nil {
		t.Fatal(err)
	}
	client := &http.Client{Timeout: 5 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	for _, tc := range []struct {
		method, path, key string
		status            int
	}{
		{"POST", "/responses", spec.MCPKey, 401},
		{"POST", "/mcp/workspace", spec.Token, 401},
		{"POST", "/mcp/ssh", spec.MCPKey, 401},
		{"POST", "/mcp/workspace", spec.MCPKey, 204},
		{"POST", "/alpha/search", spec.Token, 404},
		{"POST", "/responses?redirect=other", spec.Token, 404},
		{"POST", "/%72esponses", spec.Token, 404},
		{"POST", "/telemetry", spec.Token, 404},
		{"GET", "/responses", spec.Token, 404},
		{"CONNECT", "/responses", spec.Token, 404},
		{"POST", "/responses", spec.Token, 502},
	} {
		req, err := http.NewRequestWithContext(t.Context(), tc.method, endpoint+tc.path, nil)
		if err != nil {
			t.Fatal(err)
		}
		req.Header.Set("Authorization", "Bearer "+tc.key)
		req.Header.Set("Cookie", "untrusted")
		req.Header.Set("ChatGPT-Account-Id", "untrusted")
		req.Header.Set("X-Session-Id", "untrusted")
		resp, err := client.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		resp.Body.Close()
		if resp.StatusCode != tc.status || resp.Header.Get("Location") != "" {
			t.Errorf("%s %s returned %d, want %d without a redirect", tc.method, tc.path, resp.StatusCode, tc.status)
		}
	}
	if models.Load() != 1 || tools.Load() != 1 {
		t.Fatal("unexpected requests", models.Load(), tools.Load())
	}
}

func TestWorkerTemporaryCapabilities(t *testing.T) {
	root := "/data/zentrale.sqlite.codex"
	t.Setenv(WorkerSocketEnv, root+"/.worker.sock")
	valid := launch{Version: launchVersion(true), Temporary: true, Side: true, Token: "temporary", Bridge: "/private-ipc/.api-test", Web: webFallback}
	if err := valid.validate(root); err != nil {
		t.Fatal(err)
	}
	for _, change := range []func(*launch){
		func(s *launch) { s.Version = Version() }, func(s *launch) { s.Side = false }, func(s *launch) { s.HistoryDirectory = filepath.Join(root, strings.Repeat("a", 64)) }, func(s *launch) { s.Bridge = root + "/.api-test" }, func(s *launch) { s.Relay = root + "/.vm-test/stdio" },
	} {
		other := valid
		change(&other)
		if other.validate(root) == nil {
			t.Fatalf("accepted %+v", other)
		}
	}
}
