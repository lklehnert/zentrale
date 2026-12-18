package codexproxy

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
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
	DisableGoals     bool
	MCPURL           string
	MCPKey           string
	MCPServers       []string
	Provider         domain.Provider
	Model            domain.LanguageModel
	ReviewerModelID  string
	Relay            string
	CacheKey         string
	EnableWeb        bool
}

func codexBinary() string {
	binary := os.Getenv("ZENTRALE_CODEX_BINARY")
	if binary == "" {
		return "codex"
	}
	return binary
}

func StartSession(ctx context.Context, session Session) (*Client, error) {
	binary := codexBinary()
	if err := checkVersion(ctx, binary); err != nil {
		return nil, err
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
	var endpoint string
	var closeEndpoint func()
	if session.webProvider() == webOpenRouter {
		var err error
		endpoint, closeEndpoint, err = startOpenRouterWebEndpoint(session.Provider.Credential)
		if err != nil {
			return nil, err
		}
		defer func() {
			if closeEndpoint != nil {
				closeEndpoint()
			}
		}()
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
	client, err := Start(ctx, binary, session.Directory, env, true)
	if err != nil {
		return nil, err
	}
	client.closeEndpoint, closeEndpoint = closeEndpoint, nil
	return client, nil
}

// StartHistory starts a client for reading a saved thread without a provider
// credential or a local executor. Its caller never resumes the thread.
func StartHistory(ctx context.Context, directory string) (*Client, error) {
	binary := codexBinary()
	if err := checkVersion(ctx, binary); err != nil {
		return nil, err
	}
	return Start(ctx, binary, directory, []string{
		"PATH=" + os.Getenv("PATH"), "HOME=" + directory, "CODEX_HOME=" + directory,
		"LANG=C.UTF-8", "CODEX_EXEC_SERVER_URL=none",
	}, true)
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

func (session Session) configuration(ctx context.Context, binary, endpointOverride string) ([]string, string, error) {
	provider := session.Provider
	if err := providers.Validate(&provider); err != nil {
		return nil, "", err
	}
	endpoint, err := url.Parse(provider.BaseURL)
	if err != nil {
		return nil, "", err
	}
	switch provider.Kind {
	case "openai", "openrouter", "litellm", "opencode":
	default:
		return nil, "", fmt.Errorf("provider %s requires a Codex Responses API endpoint", provider.Kind)
	}
	// Personal URLs previously used netguard. Direct App Server requests are
	// limited to the exact official endpoints until a guarded proxy is present.
	if provider.OwnerID != "" && provider.BaseURL != "https://api.openai.com/v1" &&
		provider.BaseURL != "https://chatgpt.com/backend-api/codex" &&
		provider.BaseURL != "https://openrouter.ai/api/v1" {
		return nil, "", errors.New("custom personal provider URLs require a guarded Responses proxy")
	}
	key := provider.Credential
	headers := fmt.Sprintf(`http_headers = { "x-session-id" = %s }`, quote(session.CacheKey))
	if provider.AuthMode == "device" && provider.OAuth != nil {
		key = provider.OAuth.AccessToken
		headers = fmt.Sprintf(`http_headers = { "ChatGPT-Account-Id" = %s }`, quote(provider.OAuth.AccountID))
	}
	env := []string{
		"PATH=" + os.Getenv("PATH"), "HOME=" + session.Directory, "CODEX_HOME=" + session.Directory,
		"LANG=C.UTF-8", "ZENTRALE_CODEX_PROVIDER_KEY=" + key,
	}
	catalog, err := session.modelCatalog(ctx, binary, env)
	if err != nil {
		return nil, "", err
	}
	auth := ""
	if key != "" {
		auth = "env_key = \"ZENTRALE_CODEX_PROVIDER_KEY\""
	}
	webMode := "disabled"
	web := session.webProvider()
	standaloneSupported := web == webOpenAIResponses || web == webCodexSearch
	if standaloneSupported {
		webMode = "live"
	}
	baseURL := endpoint.String()
	if endpointOverride != "" {
		baseURL = endpointOverride
	}
	websocket := provider.Kind == "openai" && (provider.ResponsesTransport == "websocket" ||
		provider.ResponsesTransport != "http" && endpoint.Scheme == "https" &&
			(endpoint.Host == "api.openai.com" || endpoint.Host == "chatgpt.com"))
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
%s
[shell_environment_policy]
exclude = ["ZENTRALE_CODEX_PROVIDER_KEY", "ZENTRALE_CODEX_MCP_KEY"]
[features]
apps = false
code_mode = false
shell_tool = %t
standalone_web_search = %t
default_mode_request_user_input = %t
%s[analytics]
enabled = false
[feedback]
enabled = false
[otel]
exporter = "none"
trace_exporter = "none"
metrics_exporter = "none"
`, catalog, quote(session.Model.ID), quote(webMode), quote(baseURL), websocket, standaloneSupported, auth, headers, session.Relay != "", web == webCodexSearch, !session.Side, chatFeatures)
	if session.Relay == "" {
		env = append(env, "CODEX_EXEC_SERVER_URL=none")
	}
	if session.MCPURL != "" {
		env = append(env, "ZENTRALE_CODEX_MCP_KEY="+session.MCPKey)
	}
	for _, name := range []string{"huggingface", "workspace", "github", "fileshares", "ssh"} {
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
`, name, quote(session.MCPURL+"/"+name), quote(approval))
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

func (session Session) modelCatalog(ctx context.Context, binary string, env []string) (string, error) {
	if !strings.HasPrefix(session.Model.ID, "openai/") && session.ReviewerModelID == "" {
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
	main := aliasOf(session.Model.ID)
	reviewerID := session.ReviewerModelID
	if main == nil && reviewerID != "codex-auto-review" {
		if reviewerID != "" {
			slog.Warn("Using Codex default reviewer for model outside bundled catalog",
				"model", session.Model.ID, "configured_reviewer", reviewerID)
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
	if reviewerID != "" && reviewerID != session.Model.ID {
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
