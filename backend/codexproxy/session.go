package codexproxy

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"

	"github.com/lklehnert/zentrale/domain"
	"github.com/lklehnert/zentrale/providers"
)

type Session struct {
	Directory        string
	HistoryDirectory string
	Side             bool
	Temporary        bool
	DisableGoals     bool
	MCPHandler       http.Handler
	MCPServers       []string
	Provider         domain.Provider
	Model            domain.LanguageModel
	ReviewerModelID  string
	Relay            string
	CacheKey         string
	EnableWeb        bool

	// Verified but discarded generations never reach Codex's usage events.
	RejectedToolUsage func(providers.Result) error
	// One transient display per inference attempt, including corrections.
	BeginPreview func() (appendText func(string), discard func())
}

func codexBinary() string {
	binary := os.Getenv("ZENTRALE_CODEX_BINARY")
	if binary == "" {
		return "codex"
	}
	return binary
}

// A worker only gets a local capability, never a Provider, its upstream
// address, its credentials or an arbitrary executable/environment.
type launch struct {
	Version                                    string
	Directory, HistoryDirectory, Relay         string
	ModelID, ReviewerModelID                   string
	Side, DisableGoals, HistoryOnly, Temporary bool
	Web                                        webProvider
	Websocket, Buffered                        bool
	Token, MCPKey                              string
	MCPServers                                 []string
	Bridge                                     string
}

func (session Session) websocket() bool {
	p := session.Provider
	endpoint, err := url.Parse(p.BaseURL)
	return err == nil && p.Kind == "openai" && (p.ResponsesTransport == "websocket" ||
		p.ResponsesTransport != "http" && endpoint.Scheme == "https" &&
			(endpoint.Host == "api.openai.com" || endpoint.Host == "chatgpt.com"))
}

// Fail closed during rolling upgrades. A legacy worker would ignore the
// Temporary field and could put a private session on a disk-backed /tmp.
func launchVersion(temporary bool) string {
	if temporary {
		return Version() + "-tmpfs-v1"
	}
	return Version()
}

func StartSession(ctx context.Context, session Session) (*Client, error) {
	if err := providers.Validate(&session.Provider); err != nil {
		return nil, err
	}
	spec := launch{
		Version: launchVersion(session.Temporary), Directory: session.Directory, HistoryDirectory: session.HistoryDirectory,
		Relay: session.Relay, ModelID: session.Model.ID, ReviewerModelID: session.ReviewerModelID,
		Web: session.webProvider(), Websocket: session.websocket(), Buffered: providers.UsesChatBridge(session.Provider.Kind),
		Temporary: session.Temporary, Side: session.Side, DisableGoals: session.DisableGoals, MCPServers: session.MCPServers,
	}
	stop, err := serveSession(ctx, session, &spec)
	if err != nil {
		return nil, err
	}
	client, err := start(ctx, spec)
	if err != nil {
		stop()
		return nil, err
	}
	client.closeEndpoint = stop
	return client, nil
}

// History is read in the same isolated worker, without a model or tool capability.
func StartHistory(ctx context.Context, directory string) (*Client, error) {
	return start(ctx, launch{Version: Version(), Directory: directory, HistoryOnly: true})
}

func (session launch) prepare(ctx context.Context, binary, endpoint string) ([]string, error) {
	if session.HistoryOnly {
		return []string{"PATH=" + os.Getenv("PATH"), "HOME=" + session.Directory, "CODEX_HOME=" + session.Directory,
			"LANG=C.UTF-8", "CODEX_EXEC_SERVER_URL=none"}, nil
	}
	if err := os.MkdirAll(session.Directory, 0700); err != nil {
		return nil, err
	}
	// A temporary side thread has its own config. Codex
	// reads the original chat's native history using its normal thread store.
	if session.HistoryDirectory != "" {
		for _, name := range []string{"sessions", "archived_sessions"} {
			source := filepath.Join(session.HistoryDirectory, name)
			if _, err := os.Stat(source); errors.Is(err, os.ErrNotExist) {
				continue
			} else if err != nil {
				return nil, err
			}
			if err := os.Symlink(source, filepath.Join(session.Directory, name)); err != nil {
				return nil, err
			}
		}
	}
	env, config, err := session.configuration(ctx, binary, endpoint)
	if err != nil {
		return nil, err
	}
	if err := os.WriteFile(filepath.Join(session.Directory, "config.toml"), []byte(config), 0600); err != nil {
		return nil, err
	}
	executor := "include_local = false\n"
	if session.Relay != "" {
		program, err := os.Executable()
		if err != nil {
			return nil, err
		}
		executor = fmt.Sprintf(`default = "vm"
include_local = false
[[environments]]
id = "vm"
program = %s
args = ["codex-exec-relay", %s]
cwd = %s
initialize_timeout_sec = 150
[environments.env]
ZENTRALE_CODEX_PROVIDER_KEY = ""
ZENTRALE_CODEX_MCP_KEY = ""
`, quote(program), quote(session.Relay), quote(session.Directory))
	}
	if err := os.WriteFile(filepath.Join(session.Directory, "environments.toml"), []byte(executor), 0600); err != nil {
		return nil, err
	}
	if session.HistoryDirectory != "" {
		env = append(env, "CODEX_SQLITE_HOME="+session.HistoryDirectory)
	}
	return env, nil
}

var checkedBinaries sync.Map

func checkVersion(ctx context.Context, binary string) error {
	if _, ok := checkedBinaries.Load(binary); ok {
		return nil
	}
	command := exec.CommandContext(ctx, binary, "--version")
	command.Env = []string{"PATH=" + os.Getenv("PATH"), "HOME=/nonexistent"}
	version, err := command.Output()
	if err != nil {
		return fmt.Errorf("check Codex version: %w", err)
	}
	want := "codex-cli " + Version()
	if strings.TrimSpace(string(version)) != want {
		return fmt.Errorf("Zentrale requires %s", want)
	}
	checkedBinaries.Store(binary, true)
	return nil
}

func (session launch) configuration(ctx context.Context, binary, baseURL string) ([]string, string, error) {
	endpoint, err := url.Parse(baseURL)
	if err != nil || endpoint.Scheme != "http" || endpoint.Hostname() != "127.0.0.1" || endpoint.Port() == "" || endpoint.User != nil || endpoint.Path != "" || endpoint.RawQuery != "" || endpoint.Fragment != "" || session.Token == "" {
		return nil, "", errors.New("Codex requires a private loopback endpoint")
	}
	env := []string{
		"PATH=" + os.Getenv("PATH"), "HOME=" + session.Directory, "CODEX_HOME=" + session.Directory,
		"LANG=C.UTF-8", "ZENTRALE_CODEX_PROVIDER_KEY=" + session.Token,
	}
	if session.Temporary {
		env = append(env, "TMPDIR="+session.Directory)
	}
	catalog, err := session.modelCatalog(ctx, binary, env)
	if err != nil {
		return nil, "", err
	}
	auth := `env_key = "ZENTRALE_CODEX_PROVIDER_KEY"`
	// Persistent conversations have one retry budget in the engine. A
	// transport replay here would multiply provider calls on every attempt.
	if session.Buffered || (!session.Temporary && !session.Side) {
		auth += "\nrequest_max_retries = 0\nstream_max_retries = 0"
	}
	if session.Buffered {
		auth += "\nstream_idle_timeout_ms = 330000"
	}
	webMode := "disabled"
	web := session.Web
	standaloneSupported := web == webOpenAIResponses || web == webCodexSearch
	if standaloneSupported {
		webMode = "live"
	}
	chatFeatures := ""
	if session.Side {
		chatFeatures = fmt.Sprintf("goals = false\nmulti_agent_v2 = false\nview_image = %t\n[agents]\nenabled = false\n", session.Relay != "")
	} else if session.DisableGoals {
		chatFeatures = "goals = false\n"
	}
	config := fmt.Sprintf(`%smodel = %s
model_provider = "zentrale"
approval_policy = "on-request"
approvals_reviewer = "auto_review"
check_for_update_on_startup = false
web_search = %s
[model_providers.zentrale]
name = "Zentrale"
wire_api = "responses"
base_url = %s
supports_websockets = %t
supports_standalone_web_search = %t
%s
[shell_environment_policy]
exclude = ["ZENTRALE_CODEX_PROVIDER_KEY", "ZENTRALE_CODEX_MCP_KEY"]
[features]
apps = false
plugins = false
remote_plugin = false
plugin_sharing = false
skill_mcp_dependency_install = false
code_mode = false
shell_tool = %t
standalone_web_search = %t
default_mode_request_user_input = %t
%s[analytics]
enabled = false
[feedback]
enabled = false
[otel]
log_user_prompt = false
exporter = "none"
trace_exporter = "none"
metrics_exporter = "none"
`, catalog, quote(session.ModelID), quote(webMode), quote(baseURL), session.Websocket, standaloneSupported, auth, session.Relay != "", web == webCodexSearch, !session.Side, chatFeatures)
	if session.Relay == "" {
		env = append(env, "CODEX_EXEC_SERVER_URL=none")
	}
	if session.MCPKey != "" {
		env = append(env, "ZENTRALE_CODEX_MCP_KEY="+session.MCPKey)
	}
	for _, name := range []string{"huggingface", "workspace", "github", "fileshares", "ssh", "research"} {
		if !slices.Contains(session.MCPServers, name) {
			continue
		}
		approval := "auto"
		if name == "huggingface" {
			approval = "approve" // Each Hub operation waits for its account owner's confirmation.
		}
		config += fmt.Sprintf(`[mcp_servers.%s]
url = %s
bearer_token_env_var = "ZENTRALE_CODEX_MCP_KEY"
tool_timeout_sec = 1800
default_tools_approval_mode = %s
`, name, quote(baseURL+"/mcp/"+name), quote(approval))
		if name == "github" {
			config += `[mcp_servers.github.tools.read_repository]
approval_mode = "approve"
[mcp_servers.github.tools.write_repository]
approval_mode = "prompt"
`
		}
	}
	return env, config, nil
}

func quote(value string) string {
	encoded, _ := json.Marshal(value)
	return string(encoded)
}

var catalogs sync.Map

func (session launch) modelCatalog(ctx context.Context, binary string, env []string) (string, error) {
	if !strings.HasPrefix(session.ModelID, "openai/") && session.ReviewerModelID == "" {
		return "", nil
	}
	type modelCatalog struct {
		Models []map[string]json.RawMessage `json:"models"`
	}
	loaded, found := catalogs.Load(binary)
	if !found {
		command := exec.CommandContext(ctx, binary, "debug", "models", "--bundled")
		command.Env = env
		data, err := command.Output()
		if err != nil {
			return "", fmt.Errorf("read bundled Codex model catalog: %w", err)
		}
		var catalog modelCatalog
		if err := json.Unmarshal(data, &catalog); err != nil {
			return "", err
		}
		loaded, _ = catalogs.LoadOrStore(binary, catalog)
	}
	aliasOf := func(id string) map[string]json.RawMessage {
		slug := strings.TrimPrefix(id, "openai/")
		for _, entry := range loaded.(modelCatalog).Models {
			var name string
			if json.Unmarshal(entry["slug"], &name) != nil || name != slug {
				continue
			}
			alias := make(map[string]json.RawMessage, len(entry))
			for key, value := range entry {
				alias[key] = value
			}
			alias["slug"], _ = json.Marshal(id)
			return alias
		}
		return nil
	}
	main := aliasOf(session.ModelID)
	reviewerID := session.ReviewerModelID
	if main == nil && reviewerID != "codex-auto-review" {
		if reviewerID != "" {
			slog.Warn("Using Codex default reviewer for model outside bundled catalog",
				"model", session.ModelID, "configured_reviewer", reviewerID)
		}
		return "", nil
	}

	// An unbundled chat model can use the native reviewer without a parent
	// entry. Codex will resolve the chat model using its own fallback metadata.
	var catalog modelCatalog
	if main != nil {
		catalog.Models = append(catalog.Models, main)
		if reviewerID != "" {
			main["auto_review_model_override"], _ = json.Marshal(reviewerID)
		}
	}
	if reviewerID != "" && reviewerID != session.ModelID {
		if reviewer := aliasOf(reviewerID); reviewer != nil {
			catalog.Models = append(catalog.Models, reviewer)
		}
	}
	if len(catalog.Models) == 0 {
		return "", nil
	}
	data, err := json.Marshal(catalog)
	if err != nil {
		return "", err
	}
	path := filepath.Join(session.Directory, "models.json")
	if err := os.WriteFile(path, data, 0600); err != nil {
		return "", err
	}
	return "model_catalog_json = " + quote(path) + "\n", nil
}
