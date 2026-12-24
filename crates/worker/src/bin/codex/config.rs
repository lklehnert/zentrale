use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Write;
use std::{
    env, fs, io,
    net::SocketAddrV4,
    os::unix::fs::{OpenOptionsExt, symlink},
    path::Path,
    process::Command,
    sync::OnceLock,
};

pub const VERSION: &str = include_str!("../../../../../backend/codexproxy/version").trim_ascii();

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase", deny_unknown_fields)]
pub struct Launch {
    version: String,
    pub directory: String,
    history_directory: String,
    relay: String,
    #[serde(rename = "ModelID")]
    model: String,
    #[serde(rename = "ReviewerModelID")]
    reviewer: String,
    pub side: bool,
    disable_goals: bool,
    pub history_only: bool,
    pub temporary: bool,
    web: u8,
    websocket: bool,
    buffered: bool,
    token: String,
    #[serde(rename = "MCPKey")]
    mcp_key: String,
    #[serde(rename = "MCPServers")]
    servers: Option<Vec<String>>,
    pub bridge: String,
}

pub fn codex() -> Command {
    let mut cmd = Command::new(
        env::var_os("ZENTRALE_CODEX_BINARY")
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "codex".into()),
    );
    cmd.env_clear()
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("HOME", "/nonexistent");
    cmd
}

fn quote(s: &str) -> String {
    json!(s).to_string().replace('\u{7f}', "\\u007f")
}

fn write(path: &Path, data: impl AsRef<[u8]>) -> io::Result<()> {
    fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?
        .write_all(data.as_ref())
}

impl Launch {
    // All paths crossing the boundary name individual capabilities. Compare
    // raw strings so that a normalized '..', '.' or duplicate '/' never passes.
    pub fn validate(&self, root: &str) -> io::Result<()> {
        let reject = || {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid Codex worker capability",
            )
        };
        let suffix = if self.temporary { "-tmpfs-v1" } else { "" };
        if self.version.strip_suffix(suffix) != Some(VERSION) {
            return Err(reject());
        }
        let chat = |p: &str| {
            p.strip_prefix(root)
                .and_then(|s| s.strip_prefix('/'))
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        };
        let socket = |p: &str, dir: &str, prefix: &str| {
            p.strip_prefix(dir)
                .and_then(|s| s.strip_prefix(prefix))
                .is_some_and(|s| !s.is_empty() && !s.contains('/'))
        };
        let tools =
            !self.mcp_key.is_empty() || self.servers.as_ref().is_some_and(|s| !s.is_empty());
        if self.temporary
            && (!self.side
                || !self.history_directory.is_empty()
                || !self.relay.is_empty()
                || self.web != 0
                || tools)
        {
            return Err(reject());
        }
        if self.side {
            if !self.directory.is_empty()
                || self.history_only
                || (!self.history_directory.is_empty() && !chat(&self.history_directory))
            {
                return Err(reject());
            }
        } else if !chat(&self.directory) || !self.history_directory.is_empty() {
            return Err(reject());
        }
        if self.history_only {
            return if self.bridge.is_empty()
                && self.relay.is_empty()
                && self.token.is_empty()
                && !tools
            {
                Ok(())
            } else {
                Err(reject())
            };
        }
        let ipc = if self.temporary { "/private-ipc" } else { root };
        if self.token.is_empty()
            || !socket(&self.bridge, ipc, "/.api-")
            || (!self.relay.is_empty()
                && !self
                    .relay
                    .strip_suffix("/stdio")
                    .is_some_and(|p| socket(p, root, "/.vm-")))
        {
            return Err(reject());
        }
        Ok(())
    }

    pub fn command(&self, endpoint: Option<SocketAddrV4>) -> io::Result<Command> {
        let dir = Path::new(&self.directory);
        let mut cmd = codex();
        cmd.current_dir(dir)
            .env("HOME", dir)
            .env("CODEX_HOME", dir)
            .env("LANG", "C.UTF-8")
            .arg("app-server");
        // Apply to old history directories as well as newly written configs.
        for setting in [
            "skills.bundled.enabled=false",
            "features.plugins=false",
            "features.remote_plugin=false",
            "features.plugin_sharing=false",
            "features.skill_mcp_dependency_install=false",
            "analytics.enabled=false",
            "feedback.enabled=false",
            "otel.exporter=\"none\"",
            "otel.trace_exporter=\"none\"",
            "otel.metrics_exporter=\"none\"",
            "otel.log_user_prompt=false",
        ] {
            cmd.args(["-c", setting]);
        }
        if self.relay.is_empty() {
            cmd.env("CODEX_EXEC_SERVER_URL", "none");
        }
        if self.history_only {
            return Ok(cmd);
        }
        let endpoint = endpoint
            .filter(|e| e.ip().is_loopback() && e.port() != 0 && !self.token.is_empty())
            .ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(dir)?;
        if !self.history_directory.is_empty() {
            cmd.env("CODEX_SQLITE_HOME", &self.history_directory);
            for name in ["sessions", "archived_sessions"] {
                let source = Path::new(&self.history_directory).join(name);
                if source.try_exists()? {
                    symlink(source, dir.join(name))?;
                }
            }
        }
        if self.temporary {
            cmd.env("TMPDIR", dir);
        }
        cmd.env("ZENTRALE_CODEX_PROVIDER_KEY", &self.token);
        if !self.mcp_key.is_empty() {
            cmd.env("ZENTRALE_CODEX_MCP_KEY", &self.mcp_key);
        }
        let catalog = self.catalog(dir)?;
        write(&dir.join("config.toml"), self.config(endpoint, &catalog))?;
        let executor = if self.relay.is_empty() {
            "include_local = false\n".into()
        } else {
            format!(
                r#"default = "vm"
include_local = false
[[environments]]
id = "vm"
program = {}
args = ["codex-exec-relay", {}]
cwd = {}
initialize_timeout_sec = 150
[environments.env]
ZENTRALE_CODEX_PROVIDER_KEY = ""
ZENTRALE_CODEX_MCP_KEY = ""
"#,
                quote(
                    env::current_exe()?
                        .to_str()
                        .ok_or(io::ErrorKind::InvalidData)?
                ),
                quote(&self.relay),
                quote(&self.directory)
            )
        };
        write(&dir.join("environments.toml"), executor)?;
        Ok(cmd)
    }

    pub(super) fn config(&self, endpoint: SocketAddrV4, catalog: &str) -> String {
        let search = matches!(self.web, 1 | 2);
        let shell = !self.relay.is_empty();
        let mut config = format!(
            r#"{catalog}model = {}
model_provider = "zentrale"
approval_policy = "on-request"
approvals_reviewer = "auto_review"
check_for_update_on_startup = false
web_search = "{}"
[model_providers.zentrale]
name = "Zentrale"
wire_api = "responses"
base_url = "http://{endpoint}"
supports_websockets = {}
supports_standalone_web_search = {search}
env_key = "ZENTRALE_CODEX_PROVIDER_KEY"
"#,
            quote(&self.model),
            if search { "live" } else { "disabled" },
            self.websocket
        );
        if !self.side || self.temporary || self.buffered {
            config += "request_max_retries = 0\nstream_max_retries = 0\n";
        }
        if self.buffered {
            config += "stream_idle_timeout_ms = 330000\n";
        }
        config += &format!(
            r#"[shell_environment_policy]
exclude = ["ZENTRALE_CODEX_PROVIDER_KEY", "ZENTRALE_CODEX_MCP_KEY"]
[features]
apps = false
plugins = false
remote_plugin = false
plugin_sharing = false
skill_mcp_dependency_install = false
code_mode = false
shell_tool = {shell}
standalone_web_search = {}
default_mode_request_user_input = {}
multi_agent_v2 = false
view_image = {shell}
{}[agents]
enabled = false
[analytics]
enabled = false
[feedback]
enabled = false
[otel]
log_user_prompt = false
exporter = "none"
trace_exporter = "none"
metrics_exporter = "none"
"#,
            self.web == 2,
            !self.side,
            if self.side || self.disable_goals {
                "goals = false\n"
            } else {
                ""
            }
        );
        for name in [
            "huggingface",
            "workspace",
            "github",
            "fileshares",
            "ssh",
            "research",
        ] {
            if !self.servers.iter().flatten().any(|s| s == name) {
                continue;
            }
            config += &format!(
                r#"[mcp_servers.{name}]
url = "http://{endpoint}/mcp/{name}"
bearer_token_env_var = "ZENTRALE_CODEX_MCP_KEY"
tool_timeout_sec = 1800
default_tools_approval_mode = "{}"
"#,
                if name == "huggingface" {
                    "approve"
                } else {
                    "auto"
                }
            );
            if name == "github" {
                config += r#"[mcp_servers.github.tools.read_repository]
approval_mode = "approve"
[mcp_servers.github.tools.write_repository]
approval_mode = "prompt"
"#;
            }
        }
        config
    }

    fn catalog(&self, dir: &Path) -> io::Result<String> {
        if !self.model.starts_with("openai/") && self.reviewer.is_empty() {
            return Ok(String::new());
        }
        static BUNDLED: OnceLock<Vec<Value>> = OnceLock::new();
        if BUNDLED.get().is_none() {
            let out = codex().args(["debug", "models", "--bundled"]).output()?;
            if !out.status.success() {
                return Err(io::Error::other("cannot read bundled Codex models"));
            }
            let mut catalog: Value = serde_json::from_slice(&out.stdout)?;
            let models = catalog["models"]
                .as_array_mut()
                .ok_or(io::ErrorKind::InvalidData)?;
            let _ = BUNDLED.set(std::mem::take(models));
        }
        let models = self.aliases(BUNDLED.get().unwrap());
        if models.is_empty() {
            return Ok(String::new());
        }
        let path = dir.join("models.json");
        write(&path, serde_json::to_vec(&json!({"models":models}))?)?;
        Ok(format!(
            "model_catalog_json = {}\n",
            quote(path.to_str().ok_or(io::ErrorKind::InvalidData)?)
        ))
    }

    fn aliases(&self, models: &[Value]) -> Vec<Value> {
        let alias = |id: &str| {
            let slug = id.strip_prefix("openai/").unwrap_or(id);
            let mut m = models.iter().find(|m| m["slug"] == slug)?.clone();
            m["slug"] = json!(id);
            Some(m)
        };
        let mut result = Vec::new();
        if let Some(mut main) = alias(&self.model) {
            if !self.reviewer.is_empty() {
                main["auto_review_model_override"] = json!(self.reviewer);
            }
            result.push(main);
        } else if self.reviewer != "codex-auto-review" {
            return result;
        }
        if !self.reviewer.is_empty() && self.reviewer != self.model {
            result.extend(alias(&self.reviewer));
        }
        result
    }
}
