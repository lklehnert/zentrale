//! SSH access and the worker lifecycle for a selected computation target.
use super::Task;
use super::transport::{self, COMMAND_TIMEOUT, Group, Host, Scratch, quote};
use crate::{
    App, Error, Result, Store, accounts, chat, config, id, identity, routes::GuestNetwork, text,
    workspaces,
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::process::Command;

pub(super) const UNAVAILABLE: &str = "Die ausgewählte Fernmaschine ist nicht verfügbar.";
// A cold cache needs to prepare the guest before it receives any prompt.
pub const VM_START: Duration = Duration::from_secs(10 * 60);

// A managed host can install the bundle centrally. A shared Linux account
// can use its own installation on the machine-local disk instead.
const GUEST: &str = r#"
worker=/opt/zentrale/worker
if [ ! -r "$worker/microvm/chat.py" ] || [ ! -x "$worker/zentrale" ]; then
    uid=$(/usr/bin/id -u) || exit 1
    root=/var/tmp/zentrale-worker-$uid
    [ "$(LC_ALL=C /usr/bin/stat -c "%u:%a:%F" -- "$root" 2>/dev/null)" = "$uid:700:directory" ] || exit 1
    worker=$root/install
fi
exec /usr/bin/python3 -BsE "$worker/microvm/chat.py" "$@"
"#;

fn device(v: &Value) -> Option<String> {
    // Imported pool members also pass through this boundary. Only validated
    // PCI addresses may become part of a remote command.
    if v["jumpHostOnly"] == true
        || !matches!(text(v, "sandbox"), "auto" | "microvm")
        || config::sandbox(v).is_err()
        || !text(v, "microVMCommand").is_empty()
    {
        return None;
    }
    let devices = v["gpuDevices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    Some(if !devices.is_empty() {
        devices.join(",")
    } else if config::wants_gpu(v).unwrap_or_default() {
        "gpu".into()
    } else {
        "cpu".into()
    })
}

fn guest_command(action: &str, scope: &str, device: &str) -> String {
    format!(
        "exec /bin/sh -c {} sh {action} {scope} {device}",
        quote(GUEST)
    )
}

#[derive(Clone, PartialEq)]
pub(crate) struct Machine {
    config: Value,
    device: Option<String>,
    host: Host,
    owner: String,
    key: u64,
    hops: Vec<(Host, u64)>,
}

pub fn validate_machine(db: &Connection, v: &Value) -> Result<()> {
    let machine = Machine::load(db, v)?;
    if v["jumpHostOnly"] == true || machine.is_guest() {
        Ok(())
    } else {
        Err("Als Ausführungsumgebung wird nur MicroVM unterstützt.".into())
    }
}

impl Machine {
    pub(crate) fn load(db: &Connection, v: &Value) -> Result<Self> {
        let owner = text(v, "ownerId");
        let (host, key) = peer(v)?;
        let mut hops = Vec::new();
        let mut seen = std::collections::HashSet::from([text(v, "id")]);
        if !v["jumps"].is_null() {
            for value in v["jumps"].as_array().ok_or(UNAVAILABLE)? {
                let key = value.as_str().ok_or(UNAVAILABLE)?;
                if !seen.insert(key) {
                    return Err("Eine SSH-Route darf keine Schleife enthalten.".into());
                }
                let hop:Value=db.query_row("SELECT data FROM targets WHERE kind='machine' AND id=? AND coalesce(owner_id,'')=? AND parent_id=''",[key,owner],|r|r.get(0)).optional()?.ok_or(UNAVAILABLE)?;
                if hop["jumps"].as_array().is_some_and(|v| !v.is_empty()) {
                    return Err(
                        "Bitte alle Jump-Hosts direkt in der gewünschten Reihenfolge auswählen."
                            .into(),
                    );
                }
                hops.push(peer(&hop)?);
            }
        }
        Ok(Self {
            config: chat::project(
                v,
                "id name ownerId host user port jumps keyId properties gpuDevices sandbox",
            ),
            device: device(v),
            owner: owner.into(),
            host,
            key,
            hops,
        })
    }

    pub(super) fn pins(&self, db: &Connection) -> Result<Vec<String>> {
        self.hops
            .iter()
            .map(|(host, _)| host)
            .chain([&self.host])
            .map(|host| Scratch::pins(host, db, &self.owner))
            .collect()
    }

    fn ssh(
        &self,
        store: &mut Store,
        remote: &str,
        forwards: &[(&str, String)],
    ) -> Result<(Scratch, Command)> {
        let dir = Scratch::new()?;
        dir.write(
            "identity",
            &identity::machine_key(store, &self.owner, self.key)?,
        )?;
        for (i, (_, key)) in self.hops.iter().enumerate() {
            dir.write(
                &format!("hop-{i}"),
                &identity::machine_key(store, &self.owner, *key)?,
            )?;
        }
        let ssh = dir.ssh(&self.host, &store.db, &self.owner, &self.hops)?;
        let mut cmd = dir.command(&ssh[0]);
        cmd.args(&ssh[1..]);
        if !forwards.is_empty() {
            cmd.args([
                "-o",
                "ClearAllForwardings=no",
                "-o",
                "ExitOnForwardFailure=yes",
            ]);
            for (option, argument) in forwards {
                cmd.args([*option, argument.as_str()]);
            }
        }
        cmd.args(["--", "destination", remote]);
        Ok((dir, cmd))
    }

    pub(crate) fn member_id(&self) -> String {
        accounts::digest(&format!("{}@{}", self.host.user, self.host.alias()))
    }

    pub(super) fn is_guest(&self) -> bool {
        self.device.is_some()
    }

    pub(super) fn private_lease(&self, store: &mut Store, chat: &str) -> Result<Group> {
        let device = self.device.as_deref().ok_or(UNAVAILABLE)?;
        let command = guest_command("private-lease", &accounts::digest(chat), device);
        let (dir, cmd) = self.ssh(store, &command, &[])?;
        Group::start(cmd, Some(dir), UNAVAILABLE)
    }

    pub(super) fn start(
        &self,
        store: &mut Store,
        chat: &str,
        owner: &str,
        task: Task,
        network: Option<GuestNetwork>,
    ) -> Result<Group> {
        let device = self.device.as_deref().ok_or(UNAVAILABLE)?;
        let mut command = guest_command(task.name(), &accounts::digest(chat), device);
        let mut forwards = Vec::new();
        if let Some(route) = &network {
            command.push_str(&format!(
                " {} {}",
                quote(&route.remote),
                quote(&route.argument)
            ));
            forwards.push(("-R", route.forwarding()));
        }
        let (dir, cmd) = self.ssh(store, &command, &forwards)?;
        if !matches!(task, Task::PrivateChat | Task::PrivateTerminal) {
            workspaces::track(&store.db, chat, owner, &self.member_id(), &self.config)?;
        }
        Ok(Group::start(cmd, Some(dir), UNAVAILABLE)?.with_network(network))
    }

    pub(crate) async fn storage(&self, app: &App, chat: &str, clear: bool) -> Result<Value> {
        if !config::valid_id(chat) {
            return Err(Error::Internal);
        }
        // Storage operations do not require a VM or a functioning GPU.
        let action = if clear { "clear" } else { "usage" };
        let scope = accounts::digest(chat);
        let value = self.storage_request(app, action, &scope, 1024).await?;
        if value["bytes"].as_u64().is_none()
            || !value["exists"].is_boolean()
            || clear && value["exists"] != false
        {
            return Err(UNAVAILABLE.into());
        }
        Ok(value)
    }

    pub(crate) async fn storage_request(
        &self,
        app: &App,
        action: &str,
        scopes: &str,
        limit: usize,
    ) -> Result<Value> {
        let remote = format!(
            "exec /bin/sh -c {} sh {} {} cpu",
            quote(GUEST),
            quote(action),
            quote(scopes)
        );
        let answer = self.run(app, &remote, limit, COMMAND_TIMEOUT).await?;
        serde_json::from_slice(&answer).map_err(|_| UNAVAILABLE.into())
    }

    pub(super) async fn run(
        &self,
        app: &App,
        remote: &str,
        limit: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        let (_dir, cmd) = {
            let mut store = app.store()?;
            self.ssh(&mut store, remote, &[])?
        };
        transport::run_with_timeout(cmd, limit, UNAVAILABLE, timeout).await
    }
}

fn peer(v: &Value) -> Result<(Host, u64)> {
    let port = if v["port"].is_null() {
        22
    } else {
        v["port"]
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .ok_or(UNAVAILABLE)?
    };
    Ok((
        Host::new(text(v, "host"), port, text(v, "user"))?,
        v["keyId"].as_u64().ok_or(UNAVAILABLE)?,
    ))
}

pub async fn probe(app: &App, peer: &Value, pool: bool) -> Value {
    let target = app
        .store()
        .and_then(|store| Machine::load(&store.db, peer))
        .ok();
    let mut connected = false;
    let mut worker = false;
    if let Some(ref target) = target {
        connected = target
            .run(app, "printf 'Zentrale SSH ready\\n'", 1024, COMMAND_TIMEOUT)
            .await
            .is_ok_and(|r| r == b"Zentrale SSH ready\n");
        if connected && let (Some(device), Ok(scope)) = (target.device.as_deref(), id()) {
            let action = if pool { "preflight" } else { "check" };
            let command = guest_command(action, &accounts::digest(&scope), device);
            let timeout = if pool { COMMAND_TIMEOUT } else { VM_START };
            worker = target
                .run(app, &command, 1024, timeout)
                .await
                .is_ok_and(|r| r.strip_suffix(b"\n") == Some(crate::vm_worker::VERSION.as_bytes()));
        }
    }
    let guest = target.as_ref().is_some_and(Machine::is_guest);
    let verified = guest && worker && !pool;
    json!({
        "connected":connected, "worker":worker, "preflight":guest && worker && pool,
        "vmVerified":verified, "gpuVerified":verified && config::wants_gpu(peer).unwrap_or(false),
        "jumpHostOnly":peer["jumpHostOnly"], "name":peer["name"], "machineId":peer["id"],
        "error":if connected{""}else{"SSH-Zugang und Hostschlüssel prüfen."}
    })
}
