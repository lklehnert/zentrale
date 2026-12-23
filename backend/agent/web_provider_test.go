package agent

import (
	"context"
	"encoding/json"
	"io"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/lklehnert/zentrale/codexproxy"
	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/internal/codextest"
	"github.com/lklehnert/zentrale/providers"
)

func TestWebProviderSettings(t *testing.T) {
	engine := credentialTestEngine(t)
	settings, err := engine.WebSettings()
	if err != nil || settings.Provider != "auto" {
		t.Fatal(settings, err)
	}
	one, two, empty, bad := " parallel-key ", "tinfoil-key", "", "key\nheader"
	if _, err := engine.SaveWebSettings("parallel", &one, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.SaveWebSettings("tinfoil", nil, nil); err == nil {
		t.Fatal("reused the Parallel key for Tinfoil")
	}
	if _, err := engine.SaveWebSettings("tinfoil", nil, &two); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.SaveWebSettings("parallel", nil, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.SaveWebSettings("parallel", &empty, nil); err == nil {
		t.Fatal("removed active credential")
	}
	if _, err := engine.SaveWebSettings("parallel", &bad, nil); err == nil {
		t.Fatal("invalid header accepted")
	}
	if _, err := engine.SaveWebSettings("other", nil, nil); err == nil {
		t.Fatal("unsupported provider")
	}
	cfg, err := engine.webConfig()
	if err != nil || cfg.ParallelKey != "parallel-key" || cfg.TinfoilKey != two || cfg.Provider != "parallel" {
		t.Fatal("incorrect credentials")
	}
	cleared, err := engine.SaveWebSettings("auto", &empty, &empty)
	if err != nil || cleared != settings {
		t.Fatal(cleared, err)
	}
	if err := engine.Store.SetCredential(webCredential, []byte(`{"Provider":"tinfoil"}`)); err != nil {
		t.Fatal(err)
	}
	if _, err := engine.webConfig(); err == nil {
		t.Fatal("corrupt configuration fell back to automatic search")
	}
}

func TestWebProviderParallel(t *testing.T) {
	cfg := webConfig{Provider: "parallel", ParallelKey: "key"}
	t.Setenv("ZENTRALE_BRAVE_SEARCH_API_KEY", "never-use")
	t.Setenv("ZENTRALE_DDGS_PYTHON", "/never-run")
	const address = "https://example.org/article"
	var paths []string
	client := &http.Client{Transport: webTransportFunc(func(req *http.Request) (*http.Response, error) {
		if req.URL.Scheme != "https" || req.URL.Host != "eu.parallel.ai" || req.URL.RawQuery != "" || req.Method != "POST" || req.Header.Get("X-Api-Key") != "key" {
			t.Fatal("wrong endpoint or key", req.URL)
		}
		paths = append(paths, req.URL.Path)
		data, _ := io.ReadAll(req.Body)
		var body map[string]any
		if json.Unmarshal(data, &body) != nil || body["objective"] != nil || body["session_id"] != nil || body["client_model"] != nil {
			t.Fatal(string(data))
		}
		settings := body["advanced_settings"].(map[string]any)
		switch req.URL.Path {
		case "/v1/search":
			if body["mode"] != "basic" || body["search_queries"].([]any)[0] != "site:example.org keyword" || settings["max_results"] != float64(10) {
				t.Fatal(body)
			}
			return webFixture(req, 200, "application/json", `{"results":[{"title":"A","url":"https://example.org/article","excerpts":["x","y"]},{"url":"https://example.org/article"},{"url":"file:///tmp/x"},{"url":"https://another.org/"}]}`)
		case "/v1/extract":
			if body["mode"] != "fast" || body["urls"].([]any)[0] != address || settings["full_content"] == nil || settings["links"] != true {
				t.Fatal(body)
			}
			return webFixture(req, 200, "application/json", `{"results":[{"url":"https://example.org/article","full_content":"Full text","links":["https://example.org/source","http://127.0.0.1/"]}]}`)
		default:
			t.Fatal(req.URL)
			return nil, nil
		}
	})}
	res, err := searchWeb(t.Context(), client, "site:example.org keyword", false, cfg)
	if err != nil || res.Source != "Parallel" || len(res.Results) != 1 || res.Results[0].Description != "x\ny" {
		t.Fatal(res, err)
	}
	page, err := parallelRead(t.Context(), client, cfg.ParallelKey, address)
	if err != nil || page.Text != "Full text" || len(page.Links) != 1 || !slices.Equal(paths, []string{"/v1/search", "/v1/extract"}) {
		t.Fatal(page, paths, err)
	}
}

func TestWebProviderRefusesUntrustedRoutes(t *testing.T) {
	for _, url := range []string{"http://127.1", "http://127.0.0.1/", "http://[::1]/", "http://10.1.1.1", "http://169.254.169.254/latest", "http://localhost", "https://foo.internal", "https://user:pass@example.com/", "file:///tmp/file", "https://example.org:8080"} {
		if _, err := researchURL(url); err == nil {
			t.Error(url)
		}
	}
	if url, err := researchURL("https://example.org/#secret"); err != nil || url != "https://example.org/" {
		t.Fatal(url, err)
	}
	calls := 0
	client := &http.Client{Transport: webTransportFunc(func(r *http.Request) (*http.Response, error) {
		calls++
		res, err := webFixture(r, 307, "text/plain", "api-key private")
		res.Header.Set("Location", "https://elsewhere.example.org")
		return res, err
	})}
	t.Setenv("ZENTRALE_BRAVE_SEARCH_API_KEY", "never")
	_, err := searchWeb(t.Context(), client, "keyword", false, webConfig{Provider: "parallel", ParallelKey: "api-key"})
	if err == nil || strings.Contains(err.Error(), "api-key") || calls != 1 {
		t.Fatal(err, calls)
	}
	t.Setenv("ZENTRALE_INFERENCE_DIR", t.TempDir())
	_, err = searchWeb(t.Context(), client, "keyword", false, webConfig{Provider: "tinfoil", TinfoilKey: "private-key"})
	if err == nil || strings.Contains(err.Error(), "private-key") || calls != 1 {
		t.Fatal(err, calls)
	}
}

func TestWebProviderReplacesNativeSearch(t *testing.T) {
	engine, record := testEngine(t, nil)
	for _, p := range []domain.Provider{
		{Kind: "openai", AuthMode: "device"}, {Kind: "openai", AuthMode: "api"}, {Kind: "openrouter", Credential: "model-key"},
	} {
		for _, cfg := range []webConfig{{Provider: "parallel", ParallelKey: "dedicated"}, {Provider: "tinfoil", TinfoilKey: "dedicated"}, {Provider: "auto"}} {
			session := codexproxy.Session{EnableWeb: true, Provider: p}
			if err := engine.codexMCP(record, &session, nil, cfg); err != nil {
				t.Fatal(err)
			}
			hosted, _ := session.ProviderWebTools()
			if hosted != (cfg.Provider == "auto") || hosted == slices.Contains(session.MCPServers, "research") {
				t.Fatalf("incorrect routing %s %s", p.Kind, cfg.Provider)
			}
		}
	}
}

// Replace the paid service at the private SDK boundary. The fixture refuses
// any chat context or extra fields.
func installWebFixture(t *testing.T) {
	t.Helper()
	python, err := exec.LookPath("python3")
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "node"), []byte("#!"+python+"\n"+`
import json,sys,os
req=json.load(sys.stdin)
assert req["apiKey"]=="tinfoil-fixture" and req["kind"]=="tinfoil-web"
assert "secret" not in repr(req) and "tinfoil-fixture" not in repr(sys.argv)+repr(os.environ)
body=req["body"]
if body["name"]=="search":
    assert body["arguments"]=={"query":"public keywords","max_results":10,"max_content_chars":1000,"content_mode":"highlights"}
    item={"url":"https://example.org/article","title":"Result","content":"checked-snippet"}
else:
    assert body=={"name":"fetch","arguments":{"urls":["https://example.org/article"],"max_content_chars":50000}}
    item={"url":"https://example.org/article","content":"checked-page"}
print(json.dumps({"status":200,"result":{"results":[item]}}))
`), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", dir+":"+os.Getenv("PATH"))
	t.Setenv("ZENTRALE_INFERENCE_DIR", dir)
}

func TestCodexWebProviderSwitch(t *testing.T) {
	codextest.Require(t)
	installWebFixture(t)
	engine, _ := testEngine(t, providers.New())
	chat := createTestShortChat(t, engine, addTestChatUser(t, engine, "research-owner"))
	var calls atomic.Int32
	useCodexTestProvider(t, engine, providerFunction(func(_ context.Context, r providers.Request) (providers.Result, error) {
		data := JSON(r.Messages)
		if strings.Contains(data, "tinfoil-fixture") {
			t.Error("credential reached model")
		}
		switch calls.Add(1) {
		case 1:
			return providers.Result{Text: "Before switch"}, nil
		case 2:
			return providers.Result{Calls: []providers.Call{{ID: "search", Name: "web_search", Arguments: map[string]any{"query": "public keywords"}}}}, nil
		case 3:
			if !strings.Contains(data, "checked-snippet") {
				t.Error("missing checked snippet")
			}
			return providers.Result{Calls: []providers.Call{{ID: "read", Name: "web_read", Arguments: map[string]any{"url": "https://example.org/article#secret"}}}}, nil
		default:
			if !strings.Contains(data, "checked-page") {
				t.Error("missing checked page")
			}
			return providers.Result{Text: "Read checked page."}, nil
		}
	}))
	for i, msg := range []string{"secret prompt", "secret follow-up"} {
		if i == 1 {
			key := "tinfoil-fixture"
			if _, err := engine.SaveWebSettings("tinfoil", nil, &key); err != nil {
				t.Fatal(err)
			}
		}
		if _, err := engine.SubmitInput(chat.ID, NewID(), msg, "steer"); err != nil {
			t.Fatal(err)
		}
		if state := waitForAgent(t, engine, chat.ID); state.Status != "idle" {
			t.Fatal(state.Status, state.Error)
		}
	}
	if calls.Load() != 4 {
		t.Fatal("wrong number of model calls", calls.Load())
	}
}

// Threads started with a provider's native search have no saved dynamic
// search tools. Exercise the replacement MCP tools after resuming one.
func TestCodexWebProviderSwitchFromHosted(t *testing.T) {
	codextest.Require(t)
	installWebFixture(t)
	engine, record := testEngine(t, nil)
	ctx, cancel := context.WithTimeout(t.Context(), 30*time.Second)
	defer cancel()
	var calls atomic.Int32
	local := codextest.Responses(t, providerFunction(func(_ context.Context, req providers.Request) (providers.Result, error) {
		data := JSON(req.Messages)
		if strings.Contains(data, "tinfoil-fixture") {
			t.Error("credential reached model")
		}
		if strings.Contains(req.System, "user_authorization") {
			return providers.Result{Text: `{"risk_level":"low","user_authorization":"high","outcome":"allow","rationale":"Public search fixture."}`}, nil
		}
		switch calls.Add(1) {
		case 1:
			return providers.Result{Text: "Before switch"}, nil
		case 2:
			return providers.Result{Calls: []providers.Call{{
				ID: "search", Name: "mcp__research__web_search", Arguments: map[string]any{"query": "public keywords"},
			}}}, nil
		default:
			if !strings.Contains(data, "checked-snippet") {
				t.Error("missing checked MCP result")
			}
			return providers.Result{Text: "Checked."}, nil
		}
	}))
	for _, cfg := range []webConfig{{Provider: "auto"}, {Provider: "tinfoil", TinfoilKey: "tinfoil-fixture"}} {
		session := codexproxy.Session{
			Directory: engine.Store.CodexChatDirectory(record.ID), EnableWeb: true,
			Provider: domain.Provider{Kind: "openai", BaseURL: "https://api.openai.com/v1"},
			Model:    domain.LanguageModel{ID: "test"},
		}
		if err := engine.codexMCP(record, &session, nil, cfg); err != nil {
			t.Fatal(err)
		}
		// Configure routing as for the official endpoint, then use a local model.
		session.Provider.BaseURL = local
		client, err := codexproxy.StartSession(ctx, session)
		if err != nil {
			t.Fatal(err)
		}
		settings := map[string]any{"environments": []string{}}
		thread, err := codexproxy.OpenChat(ctx, engine.Store, client, codexproxy.Chat{Record: record, ProviderID: "test"}, settings, settings)
		if err == nil {
			err = client.Turn(ctx, thread.ThreadID, map[string]any{
				"input": []map[string]string{{"type": "text", "text": "secret prompt"}},
			}, func(_ context.Context, msg codexproxy.Message) error { return client.Reject(msg) })
		}
		client.Close()
		if err != nil {
			t.Fatal(err)
		}
	}
	if calls.Load() != 3 {
		t.Fatal("wrong number of model calls", calls.Load())
	}
}
