//! Local placement uses the same worker protocol as an SSH placement.
use super::*;
use std::os::unix::fs::DirBuilderExt;

const MISSING: &str = "Die lokale MicroVM ist nicht verfügbar.";
const PRIVATE: &str = "Die private MicroVM benötigt einen Arbeitsspeicher-Mount ohne Swap.";

const SCRIPT: &str = "/opt/zentrale/worker/microvm/chat.py";
const MACHINE: &str = "local-worker";

#[derive(Clone, PartialEq)]
pub struct Local {
    scope: String,
    cache: PathBuf,
    ram: Option<Arc<Directory>>,
    chat: Option<(String, String)>,
}

#[derive(PartialEq)]
struct Directory(PathBuf);
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Local {
    pub fn configured() -> bool {
        guest_cache().is_some()
    }

    pub fn private() -> Result<Self> {
        let cache = guest_cache().ok_or(Error::ActionRequired(VM_REQUIRED))?;
        let dedicated = PathBuf::from("/zentrale-private");
        let root = if dedicated.is_dir() {
            dedicated
        } else {
            PathBuf::from("/dev/shm")
        };
        if !zentrale_worker::swap_disabled() || !zentrale_worker::is_tmpfs(&root) {
            return Err(PRIVATE.into());
        }
        let scope = accounts::digest(&id()?);
        let path = root.join(format!("zentrale-private-{scope}"));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|_| PRIVATE)?;
        Ok(Self {
            scope,
            cache,
            ram: Some(Arc::new(Directory(path))),
            chat: None,
        })
    }

    pub fn regular(agent: &str, owner: &str) -> Option<Self> {
        Some(Self {
            scope: accounts::digest(agent),
            cache: guest_cache()?,
            ram: None,
            chat: Some((agent.into(), owner.into())),
        })
    }

    fn command(cache: &std::path::Path) -> tokio::process::Command {
        let mut command = tokio::process::Command::new("/usr/bin/python3");
        command
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .env("ZENTRALE_LOCAL_VM_ROOT", cache)
            .args(["-BsE", SCRIPT]);
        command
    }

    pub async fn start(
        &self,
        app: &App,
        network: Network,
        identity: Option<goose::GuestIdentity>,
        task: Task,
    ) -> Result<vm_worker::Remote> {
        let route = app
            .turns
            .routes
            .guest(network)
            .await
            .map_err(|_| VPN_REMOTE)?;
        if self.ram.is_some() && route.is_none() {
            return Err(PRIVATE.into());
        }
        let mut command = Self::command(&self.cache);
        command.args(["local", task.name(), &self.scope]);
        if let Some(ram) = &self.ram {
            command.arg(&ram.0);
        } else {
            command.arg("-");
        }
        if let Some(arg) = super::python::worker_arg(&app.store()?.db)? {
            command.arg(arg);
        }
        if let Some(route) = &route {
            command.arg(&route.socket).arg(&route.argument);
        }
        if let Some((chat, owner)) = &self.chat {
            workspaces::track(
                &app.store()?.db,
                chat,
                owner,
                MACHINE,
                "",
                &json!({
                    "local":true,"name":"Zentrale","host":""
                }),
            )?;
        }
        let group = Group::start(command, None, MISSING)?.with_network(route);
        Ok(vm_worker::Remote { group, identity })
    }
    pub async fn storage(agent: &str, clear: bool) -> Result<Value> {
        Self::storage_request(
            if clear { "clear" } else { "usage" },
            &accounts::digest(agent),
            1024,
        )
        .await
    }

    pub(crate) async fn storage_request(action: &str, scopes: &str, limit: usize) -> Result<Value> {
        let cache = cache().ok_or(MISSING)?;
        let mut command = Self::command(&cache);
        command.args([action, scopes, "cpu"]);
        let answer = transport::run(command, limit, MISSING).await?;
        serde_json::from_slice(&answer).map_err(|_| MISSING.into())
    }
}

fn guest_cache() -> Option<PathBuf> {
    let path = cache()?;
    if std::env::consts::ARCH != "x86_64" || !std::path::Path::new(SCRIPT).is_file() {
        return None;
    }
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .ok()?;
    Some(path)
}

fn cache() -> Option<PathBuf> {
    env::var_os("ZENTRALE_VM_DATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}
