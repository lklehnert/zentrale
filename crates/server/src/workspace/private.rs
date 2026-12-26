//! A private remote workspace exists only while its SSH lease is open.
use super::*;
use tokio::io::AsyncReadExt;

const OFFLINE: &str = "Die Fernmaschine stellt keinen privaten Arbeitsspeicher bereit.";
const READY: &[u8] = b"ZENTRALE_PRIVATE_READY\n";

fn machines(db: &Connection, target: &str) -> Result<Vec<Machine>> {
    let (kind, id) = target.split_once(':').ok_or(OFFLINE)?;
    Ok(targets::members(db, kind, id)?
        .iter()
        .filter_map(|row| Machine::load(db, row).ok())
        .filter(|machine| machine.is_guest() && machine.pins(db).is_ok())
        .collect())
}

pub fn private_targets(db: &Connection, user: &Value) -> Result<Vec<Value>> {
    Ok(targets::choices(db, user, false)?
        .into_iter()
        .filter(|choice| {
            let target = format!("{}:{}", text(choice, "kind"), text(choice, "id"));
            machines(db, &target).is_ok_and(|list| !list.is_empty())
        })
        .collect())
}

#[derive(Clone)]
pub(crate) enum PrivateVm {
    Local(Local),
    Remote {
        machine: Box<Machine>,
        scope: String,
    },
}

impl PrivateVm {
    pub async fn start(
        &self,
        app: &App,
        network: Network,
        identity: Option<goose::GuestIdentity>,
    ) -> Result<goose::Remote> {
        self.launch(app, network, identity, Task::Chat).await
    }

    pub async fn terminal(&self, app: &App, network: Network) -> Result<Group> {
        Ok(self.launch(app, network, None, Task::Terminal).await?.group)
    }

    async fn launch(
        &self,
        app: &App,
        network: Network,
        identity: Option<goose::GuestIdentity>,
        task: Task<'_>,
    ) -> Result<goose::Remote> {
        match self {
            Self::Local(local) => local.start(app, network, identity, task).await,
            Self::Remote { machine, scope } => {
                let route = app
                    .turns
                    .routes
                    .guest(network)
                    .await
                    .map_err(|_| VPN_REMOTE)?
                    .ok_or(VPN_REMOTE)?;
                let mut store = app.store()?;
                let task = if matches!(task, Task::Terminal) {
                    Task::PrivateTerminal
                } else {
                    Task::PrivateChat
                };
                let group = machine.start(&mut store, scope, "", task, Some(route))?;
                Ok(goose::Remote { group, identity })
            }
        }
    }
}

pub(crate) struct Private {
    pub vm: PrivateVm,
    lease: Option<Group>,
    target: String,
    pins: Vec<String>,
}

impl Private {
    pub async fn open(app: &App, owner: &str, target: &str) -> Result<Option<Self>> {
        if target.is_empty() {
            return Ok(Local::private()?.map(|local| Self {
                vm: PrivateVm::Local(local),
                lease: None,
                target: String::new(),
                pins: Vec::new(),
            }));
        }
        let scope = id()?;
        let (machine, pins, mut lease) = {
            let mut store = app.store()?;
            let user = account(&store.db, owner)?;
            targets::validate(&store.db, &user, target, false)?;
            let mut hosts = machines(&store.db, target)?;
            if hosts.is_empty() {
                return Err(OFFLINE.into());
            }
            let slot = u32::from_str_radix(&scope[..8], 16).map_err(|_| Error::Internal)? as usize
                % hosts.len();
            let machine = hosts.swap_remove(slot);
            let pins = machine.pins(&store.db)?;
            let lease = machine.private_lease(&mut store, &scope)?;
            (machine, pins, lease)
        };
        let mut hello = [0; READY.len()];
        let output = lease.0.stdout.as_mut().ok_or(OFFLINE)?;
        tokio::time::timeout(Duration::from_secs(30), output.read_exact(&mut hello))
            .await
            .map_err(|_| OFFLINE)?
            .map_err(|_| OFFLINE)?;
        if hello != READY {
            return Err(OFFLINE.into());
        }
        lease.authenticated();
        Ok(Some(Self {
            vm: PrivateVm::Remote {
                machine: Box::new(machine),
                scope,
            },
            lease: Some(lease),
            target: target.into(),
            pins,
        }))
    }

    pub fn check(&mut self, db: &Connection, owner: &str) -> Result<()> {
        let PrivateVm::Remote { machine, .. } = &self.vm else {
            return Ok(());
        };
        let user = account(db, owner)?;
        if self
            .lease
            .as_mut()
            .ok_or(Error::Session)?
            .0
            .try_wait()
            .map_err(|_| OFFLINE)?
            .is_some()
            || targets::validate(db, &user, &self.target, false).is_err()
            || !machines(db, &self.target)?.contains(machine)
            || machine.pins(db)? != self.pins
        {
            return Err(Error::Session);
        }
        Ok(())
    }
}

fn account(db: &Connection, owner: &str) -> Result<Value> {
    db.query_row(
        "SELECT json_object('id',id,'role',role) FROM users WHERE id=? AND NOT disabled",
        [owner],
        |row| row.get(0),
    )
    .optional()?
    .ok_or(Error::Session)
}
