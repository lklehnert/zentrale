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
pub(super) const POOL_UNAVAILABLE: &str =
    "Im Pool ist derzeit keine Maschine mit einem einsatzbereiten MicroVM-Worker erreichbar.";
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

fn vm_command(db: &Connection, action: &str, scope: &str, device: &str) -> Result<String> {
    let mut command = guest_command(action, scope, device);
    if let Some(arg) = super::python::worker_arg(db)? {
        command.push(' ');
        command.push_str(&quote(&arg));
    }
    Ok(command)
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
                "id name ownerId host user port jumps keyId properties gpuDevices sandbox legacyPoolId poolId",
            ),
            device: device(v),
            owner: owner.into(),
            host,
            key,
            hops,
        })
    }

    pub(super) fn pins(&self, db: &Connection) -> Result<Vec<String>> {
        let mut pins = self
            .hops
            .iter()
            .map(|(host, _)| Scratch::pins(host, db, &self.owner))
            .collect::<Result<Vec<_>>>()?;
        let pool = text(&self.config, "legacyPoolId");
        let hosts = if pool.is_empty() {
            None
        } else {
            // Preserve the imported pool's own known_hosts policy, including
            // CA patterns and revocations. It only applies to its members.
            let hosts: String = db
                .query_row(
                    "SELECT coalesce(p.data->>'knownHosts','') FROM targets p
                 WHERE p.kind='pool' AND p.id=? AND p.parent_id='' AND coalesce(p.owner_id,'')=?
                   AND p.data->>'keyId'=? AND EXISTS(
                     SELECT 1 FROM json_each(p.data,'$.machines') m
                     WHERE m.value->>'host'=? AND m.value->>'user'=?
                       AND coalesce(m.value->>'port',22)=?)",
                    rusqlite::params![
                        pool,
                        self.owner,
                        i64::try_from(self.key).map_err(|_| UNAVAILABLE)?,
                        self.host.name,
                        self.host.user,
                        self.host.port
                    ],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or(UNAVAILABLE)?;
            Some(hosts).filter(|s| !s.trim().is_empty())
        };
        pins.push(match hosts {
            Some(hosts) => hosts,
            None => Scratch::pins(&self.host, db, &self.owner)?,
        });
        Ok(pins)
    }

    fn ssh(
        &self,
        store: &mut Store,
        remote: &str,
        forwards: &[(&str, String)],
    ) -> Result<(Scratch, Command)> {
        let pins = self.pins(&store.db)?;
        let dir = Scratch::new()?;
        let pool = text(&self.config, "poolId");
        let pool = if pool.is_empty() {
            text(&self.config, "legacyPoolId")
        } else {
            pool
        };
        let (purpose, target) = if pool.is_empty() {
            ("machine", text(&self.config, "id"))
        } else {
            ("pool", pool)
        };
        dir.write(
            "identity",
            &identity::machine_key(store, &self.owner, self.key, purpose, target)?,
        )?;
        for (i, (_, key)) in self.hops.iter().enumerate() {
            let target = self.config["jumps"][i].as_str().ok_or(UNAVAILABLE)?;
            dir.write(
                &format!("hop-{i}"),
                &identity::machine_key(store, &self.owner, *key, "machine", target)?,
            )?;
        }
        let ssh = dir.ssh(&self.host, &self.hops, &pins)?;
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
        target: &str,
    ) -> Result<Group> {
        let device = self.device.as_deref().ok_or(UNAVAILABLE)?;
        let mut command = vm_command(&store.db, task.name(), &accounts::digest(chat), device)?;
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
            workspaces::track(
                &store.db,
                chat,
                owner,
                &self.member_id(),
                target,
                &self.config,
            )?;
        }
        Ok(Group::start(cmd, Some(dir), UNAVAILABLE)?.with_network(network))
    }

    pub(super) async fn ready(&self, app: &App) -> bool {
        let Some(device) = self.device.as_deref() else {
            return false;
        };
        let command = app.store().and_then(|store| {
            vm_command(
                &store.db,
                "preflight",
                &accounts::digest("preflight"),
                device,
            )
        });
        if let Ok(command) = command {
            self.run(app, &command, 1024, Duration::from_secs(12))
                .await
                .is_ok_and(|r| r.strip_suffix(b"\n") == Some(crate::vm_worker::VERSION.as_bytes()))
        } else {
            false
        }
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
    let check: Result<(bool, bool)> = async {
        let target = app
            .store()
            .and_then(|store| Machine::load(&store.db, peer))?;
        let output = target
            .run(app, "printf 'Zentrale SSH ready\\n'", 1024, COMMAND_TIMEOUT)
            .await?;
        if output != b"Zentrale SSH ready\n" {
            return Err("Der SSH-Testbefehl hat eine unerwartete Ausgabe geliefert.".into());
        }
        let worker = if pool {
            target.ready(app).await
        } else if let (Some(device), Ok(scope)) = (target.device.as_deref(), id()) {
            let command = app.store().and_then(|store| {
                vm_command(&store.db, "check", &accounts::digest(&scope), device)
            });
            if let Ok(command) = command {
                target
                    .run(app, &command, 1024, VM_START)
                    .await
                    .is_ok_and(|r| {
                        r.strip_suffix(b"\n") == Some(crate::vm_worker::VERSION.as_bytes())
                    })
            } else {
                false
            }
        } else {
            false
        };
        Ok((target.is_guest(), worker))
    }
    .await;
    let (guest, worker) = check.as_ref().copied().unwrap_or_default();
    let verified = guest && worker && !pool;
    let missing_host_key = match &check {
        Err(Error::MissingSshHostKey(host)) => Some(host),
        _ => None,
    };
    json!({
        "connected":check.is_ok(), "worker":worker, "preflight":guest && worker && pool,
        "vmVerified":verified, "gpuVerified":verified && config::wants_gpu(peer).unwrap_or(false),
        "jumpHostOnly":peer["jumpHostOnly"], "name":peer["name"], "machineId":peer["id"],
        "error":check.as_ref().err().map_or("", Error::message), "missingHostKey":missing_host_key
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_pool_keeps_its_host_trust_and_ownership() {
        let scratch = Scratch::new().unwrap();
        let db = crate::database::prepare(&scratch.0.join("pool.sqlite")).unwrap();
        let ca = "@cert-authority *.worker.test ssh-ed25519 fixture";
        let pool = json!({
            "id": "test-pool", "name": "Test pool", "ownerId": "owner", "keyId": 7,
            "knownHosts": ca,
            "machines": [{"host": "one.worker.test", "user": "runner", "sandbox": "microvm"}],
        });
        db.execute(
            "INSERT INTO targets(kind,id,data) VALUES ('pool','test-pool',?)",
            [pool],
        )
        .unwrap();
        for (account, count) in [("owner", 1), ("other", 0)] {
            let user = json!({"id": account, "role": "user"});
            let placement = crate::workspace::placement(&db, &user).unwrap();
            assert_eq!(placement["targets"].as_array().unwrap().len(), count);
        }
        let mut peer = crate::targets::members(&db, "pool", "test-pool")
            .unwrap()
            .remove(0);
        let machine = Machine::load(&db, &peer).unwrap();
        assert_eq!(machine.pins(&db).unwrap(), [ca]);
        peer["host"] = "two.worker.test".into();
        assert!(Machine::load(&db, &peer).unwrap().pins(&db).is_err());
    }
}
