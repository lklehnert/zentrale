//! Authorize and start the chat VM and provision its SSH identity.
use super::*;
mod local;
mod machine;
mod private;
mod transport;
pub use local::Local;
use machine::UNAVAILABLE;
pub(crate) use machine::{Machine, VM_START, probe, validate_machine};
pub(crate) use private::PrivateWorkspace;
use std::collections::BTreeMap;
pub(crate) use transport::Group;
use transport::{Host, Scratch};

pub const VM_STARTING: &str = "MicroVM wird gestartet …";
pub const VM_REQUIRED: &str = "Wähle eine Maschine oder einen Pool für die MicroVM.";
pub const VPN_REMOTE: &str = "Für VPN oder Tor wird eine Netzverbindung für die MicroVM benötigt.";

pub fn select(db: &Connection, user: &Value, agent: &mut Value, target: &str) -> Result<()> {
    let current = if agent["preferredTarget"] == target {
        text(agent, "preferredMember").to_owned()
    } else {
        String::new()
    };
    targets::select(db, user, agent, target)?;
    agent["remoteGoose"] = (!target.is_empty()).into();
    let member = if target.is_empty() {
        String::new()
    } else {
        let peers = private::guest_machines(db, target)?;
        peers
            .iter()
            .find(|machine| machine.member_id() == current)
            .or_else(|| (!peers.is_empty()).then(|| &peers[slot(text(agent, "id")) % peers.len()]))
            .ok_or("Diese Maschine kann keine MicroVM für den Chat ausführen.")?
            .member_id()
    };
    agent["preferredMember"] = member.into();
    Ok(())
}

fn slot(scope: &str) -> usize {
    u32::from_str_radix(&accounts::digest(scope)[..8], 16).unwrap() as usize
}

pub fn placement(db: &Connection, user: &Value) -> Result<Value> {
    Ok(json!({
        "targets": private::guest_targets(db, user)?,
        "local": Local::configured(),
    }))
}

pub fn default_target(db: &Connection, user: &Value) -> Result<Option<String>> {
    if Local::configured() {
        return Ok(None);
    }
    let peers = private::guest_targets(db, user)?;
    Ok(match peers.as_slice() {
        [peer] => Some(format!("{}:{}", text(peer, "kind"), text(peer, "id"))),
        _ => None,
    })
}

pub(crate) enum Task<'a> {
    Chat,
    PrivateChat,
    PrivateTerminal,
    Terminal,
    Editor(&'a crate::editor::Bridge),
}

impl Task<'_> {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Chat => "serve",
            Self::PrivateChat => "private-serve",
            Self::PrivateTerminal => "private-terminal",
            Self::Terminal => "terminal",
            Self::Editor(_) => "editor",
        }
    }

    pub fn bootstrap(&self) -> Option<&str> {
        match self {
            Self::Editor(bridge) => Some(&bridge.prefix),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Grant {
    agent: String,
    owner: String,
    urls: Vec<String>,
    machine: Option<Machine>,
    worker_pins: Option<Vec<String>>,
    repository_keys: Vec<bool>,
    manual_ssh: bool,
    github_keys: Vec<(Option<String>, goose::GithubRepository)>,
    hosts: String,
    network: Network,
    local: Option<Local>,
}
impl Grant {
    pub fn resolve(db: &Connection, a: &Value) -> Result<Option<Self>> {
        let sources = a["repositories"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let remote_agent = a["remoteGoose"] == true;
        let owner = text(a, "chatOwnerId");
        let agent = text(a, "id");
        let local = if remote_agent {
            None
        } else {
            Local::regular(agent, owner)
        };
        if !remote_agent && local.is_none() {
            return Ok(None);
        }
        if !config::valid_id(agent) || lifecycle::imported(a) {
            return Err(chat::GONE.into());
        }
        let network = Network::read(a, "requireVpn")?;
        let target = text(a, "preferredTarget");
        let machine = if target.is_empty() {
            None
        } else {
            let user:Value=db.query_row("SELECT json_object('id',id,'role',role) FROM users WHERE id=? AND NOT disabled",[owner],|r|r.get(0)).optional()?.ok_or(chat::GONE)?;
            targets::validate(db, &user, target, false)?;
            let (kind, key) = target.split_once(':').ok_or(UNAVAILABLE)?;
            let peers = targets::members(db, kind, key)?;
            let bound = text(a, "preferredMember");
            Some(if bound.is_empty() {
                Machine::load(db, &peers[slot(agent) % peers.len()])?
            } else {
                peers
                    .iter()
                    .filter_map(|row| Machine::load(db, row).ok())
                    .find(|machine| machine.member_id() == bound)
                    .ok_or(UNAVAILABLE)?
            })
        };
        if remote_agent
            && network != Network::Direct
            && !machine.as_ref().is_some_and(Machine::is_guest)
        {
            return Err(VPN_REMOTE.into());
        }
        // Keep the complete route bound to the turn. Removing a trust
        // entry, including one on a jump host, interrupts the worker.
        let worker_pins = if remote_agent {
            Some(machine.as_ref().ok_or(UNAVAILABLE)?.pins(db)?)
        } else {
            None
        };
        let mut repository_keys = Vec::new();
        let mut manual_ssh = false;
        let mut github_keys = Vec::new();
        let mut hosts = BTreeMap::new();
        if local.is_some()
            || worker_pins.is_some() && machine.as_ref().is_some_and(Machine::is_guest)
        {
            let bindings = git_providers::active(db, owner, agent)?;
            for binding in &bindings {
                let url = text(binding, "url");
                if !sources.iter().any(|source| source["url"] == url) {
                    continue;
                }
                let compatible = binding["compatible"] == true;
                let scope = binding["scope"].as_str();
                if let Some(name) = url.strip_prefix("git@github.com:") {
                    github_keys.push((
                        scope.map(str::to_owned),
                        goose::GithubRepository {
                            name: name.into(),
                            public_key: text(binding, "publicKey").into(),
                        },
                    ));
                }
                if scope.is_none() && !repository_keys.contains(&compatible) {
                    repository_keys.push(compatible);
                }
            }
            for source in sources {
                let url = text(source, "url");
                if let Some((host, pinned)) = repository_host(db, owner, url)? {
                    hosts.insert(host, pinned);
                    manual_ssh |= !bindings.iter().any(|binding| binding["url"] == url);
                }
            }
        }
        Ok(Some(Self {
            worker_pins,
            network,
            local,
            repository_keys,
            manual_ssh,
            github_keys,
            hosts: hosts.into_values().collect(),
            agent: agent.into(),
            owner: owner.into(),
            machine,
            urls: sources.iter().map(|v| text(v, "url").to_owned()).collect(),
        }))
    }

    pub async fn worker(&self, app: &App) -> Result<goose::Remote> {
        self.start(app, Task::Chat).await
    }

    pub fn guest(&self) -> bool {
        self.local.is_some()
            || self.worker_pins.is_some() && self.machine.as_ref().is_some_and(Machine::is_guest)
    }

    async fn start(&self, app: &App, task: Task<'_>) -> Result<goose::Remote> {
        let identity = {
            let mut store = app.store()?;
            self.check(&store.db)?;
            if !matches!(task, Task::Chat) && lifecycle::busy(&store.db, &self.agent)? {
                return Err("Diese Unterhaltung hat bereits eine laufende MicroVM.".into());
            }
            if !matches!(task, Task::Chat)
                || !self.manual_ssh
                    && self.repository_keys.is_empty()
                    && self.github_keys.is_empty()
            {
                None
            } else {
                let mut keys = self
                    .repository_keys
                    .iter()
                    .map(|compatible| {
                        identity::secret(&mut store, &self.agent, *compatible, false)?
                            .ok_or(chat::GONE.into())
                    })
                    .collect::<Result<Vec<_>>>()?;
                if self.manual_ssh {
                    if !self.repository_keys.contains(&false) {
                        keys.push(
                            identity::secret(&mut store, &self.agent, false, true)?
                                .ok_or(chat::GONE)?,
                        );
                    }
                    if !self.repository_keys.contains(&true)
                        && let Some(key) = identity::secret(&mut store, &self.agent, true, false)?
                    {
                        keys.push(key);
                    }
                }
                for scope in self
                    .github_keys
                    .iter()
                    .filter_map(|(scope, _)| scope.as_deref())
                {
                    keys.push(
                        identity::repository(&mut store, &self.agent, scope, false)?
                            .ok_or(chat::GONE)?,
                    );
                }
                Some(goose::GuestIdentity {
                    keys,
                    hosts: self.hosts.clone(),
                    repositories: self
                        .github_keys
                        .iter()
                        .map(|(_, key)| key.clone())
                        .collect(),
                })
            }
        };
        if let Some(local) = &self.local {
            return local.start(app, self.network, identity, task).await;
        }
        let network = app
            .turns
            .routes
            .guest(self.network)
            .await
            .map_err(|_| VPN_REMOTE)?;
        let mut store = app.store()?;
        self.check(&store.db)?;
        let group = self.machine.as_ref().ok_or(UNAVAILABLE)?.start(
            &mut store,
            &self.agent,
            &self.owner,
            task,
            network,
        )?;
        Ok(goose::Remote { group, identity })
    }

    pub async fn terminal(&self, app: &App) -> Result<Group> {
        Ok(self.start(app, Task::Terminal).await?.group)
    }

    pub fn uses_local_guest(&self) -> bool {
        self.local.is_some()
    }

    pub async fn editor(&self, app: &App, bridge: &crate::editor::Bridge) -> Result<Group> {
        Ok(self.start(app, Task::Editor(bridge)).await?.group)
    }

    pub fn check(&self, db: &Connection) -> Result<()> {
        let a = chat::editable(db, &self.owner, &self.agent)?;
        if Self::resolve(db, &a)?.as_ref() != Some(self) {
            return Err(chat::GONE.into());
        }
        Ok(())
    }
}

pub fn validate_url(url: &str) -> Result<()> {
    transport::origin(url).map(drop)
}

pub fn repository_host(
    db: &Connection,
    owner: &str,
    url: &str,
) -> Result<Option<(String, String)>> {
    let Some(host) = transport::origin(url)? else {
        return Ok(None);
    };
    let pinned = Scratch::pins(&host, db, owner)
        .or_else(|_| Scratch::pins(&host, db, ""))
        .unwrap_or_else(|_| {
            // https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/githubs-ssh-key-fingerprints
            if host.name == "github.com" && host.port == 22 {
                "github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n".into()
            } else {
                String::new()
            }
        });
    Ok(Some((host.alias(), pinned)))
}

pub fn valid_alias(alias: &str) -> bool {
    let (host, port) = match alias.strip_prefix('[').and_then(|v| v.split_once("]:")) {
        Some((host, port)) => (host, port.parse().unwrap_or(0)),
        None => (alias, 22),
    };
    Host::new(host, port, "git").is_ok_and(|h| h.alias() == alias)
}
