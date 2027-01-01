//! A private remote workspace exists only while its SSH lease is open.
use super::*;
use tokio::io::AsyncReadExt;

const OFFLINE: &str = "Die Fernmaschine stellt keinen privaten Arbeitsspeicher bereit.";
const LOST: &str = "Das temporäre Arbeitsverzeichnis ist nach einem Verbindungsabbruch nicht mehr verfügbar. Das nächste VM-Werkzeug startet mit einem neuen Verzeichnis.";
const READY: &[u8] = b"ZENTRALE_PRIVATE_READY\n";

pub(super) fn guest_machines(db: &Connection, target: &str) -> Result<Vec<Machine>> {
    Ok(guest_routes(db, target)?
        .into_iter()
        .map(|(machine, _)| machine)
        .collect())
}

pub(super) fn guest_routes(db: &Connection, target: &str) -> Result<Vec<(Machine, Vec<String>)>> {
    let (kind, id) = target.split_once(':').ok_or(OFFLINE)?;
    Ok(targets::members(db, kind, id)?
        .iter()
        .filter_map(|row| Machine::load(db, row).ok())
        .filter(Machine::is_guest)
        .filter_map(|machine| machine.pins(db).ok().map(|pins| (machine, pins)))
        .collect())
}

pub(super) fn guest_targets(db: &Connection, user: &Value) -> Result<Vec<Value>> {
    Ok(targets::choices(db, user, false)?
        .into_iter()
        .filter(|choice| {
            let target = format!("{}:{}", text(choice, "kind"), text(choice, "id"));
            guest_machines(db, &target).is_ok_and(|list| !list.is_empty())
        })
        .collect())
}

pub(crate) struct PrivateWorkspace {
    owner: String,
    selection: tokio::sync::Mutex<Selection>,
    keys: Mutex<identity::Temporary>,
}

struct Selection {
    target: String,
    lease: Option<Private>,
}

impl PrivateWorkspace {
    pub fn new(owner: &str, target: &str) -> Self {
        Self {
            owner: owner.to_owned(),
            selection: tokio::sync::Mutex::new(Selection {
                target: target.into(),
                lease: None,
            }),
            keys: Mutex::default(),
        }
    }

    async fn vm(&self, app: &App) -> Result<PrivateVm> {
        let mut selection = self.selection.lock().await;
        if let Some(private) = &mut selection.lease {
            private.authorize(&app.store()?.db, &self.owner)?;
            if private.connected()? {
                return Ok(private.vm.clone());
            }
            selection.lease = None;
            // A new workspace cannot satisfy a command that expects files
            // from the previous lease. Give the model that information first.
            return Err(Error::ActionRequired(LOST));
        }
        let mut target = selection.target.clone();
        if target.is_empty() {
            let store = app.store()?;
            let user = account(&store.db, &self.owner)?;
            target = super::default_target(&store.db, &user)?.unwrap_or_default();
            if target.is_empty() && !Local::configured() {
                return Err(Error::ActionRequired(VM_REQUIRED));
            }
        }
        let private = Private::open(app, &self.owner, &target).await?;
        private.authorize(&app.store()?.db, &self.owner)?;
        let vm = private.vm.clone();
        selection.lease = Some(private);
        Ok(vm)
    }

    pub fn has_target(&self, db: &Connection) -> Result<bool> {
        if Local::configured()
            || self
                .selection
                .try_lock()
                .is_ok_and(|choice| !choice.target.is_empty() || choice.lease.is_some())
        {
            return Ok(true);
        }
        let user = account(db, &self.owner)?;
        Ok(super::default_target(db, &user)?.is_some())
    }

    pub fn check(&self, app: &App) -> Result<()> {
        if let Ok(selection) = self.selection.try_lock()
            && let Some(private) = &selection.lease
        {
            private.authorize(&app.store()?.db, &self.owner)?;
        }
        Ok(())
    }

    pub fn select(&self, app: &App, target: &str) -> Result<()> {
        let mut selection = self
            .selection
            .try_lock()
            .map_err(|_| "Warte, bis die laufende Arbeit beendet ist.")?;
        if let Some(private) = &mut selection.lease
            && private.connected()?
        {
            return Err(
                "Diese Unterhaltung hat bereits ein Arbeitsverzeichnis auf einer Maschine.".into(),
            );
        }
        if target.is_empty() {
            if !Local::configured() {
                return Err(VM_REQUIRED.into());
            }
        } else {
            let store = app.store()?;
            let user = account(&store.db, &self.owner)?;
            targets::validate(&store.db, &user, target, false)?;
            if guest_machines(&store.db, target)?.is_empty() {
                return Err(OFFLINE.into());
            }
        }
        selection.lease = None;
        selection.target = target.into();
        Ok(())
    }

    pub fn keys(&self, compatible: bool) -> Result<Value> {
        self.keys
            .lock()
            .map_err(|_| Error::Internal)?
            .keys(compatible)
    }

    pub async fn start(self: &Arc<Self>, app: &App, network: Network) -> Result<vm_worker::Remote> {
        let vm = self.vm(app).await?;
        let workspace = self.clone();
        let identity =
            blocking(move || workspace.keys.lock().map_err(|_| Error::Internal)?.guest()).await?;
        vm.start(app, network, Some(identity)).await
    }

    pub async fn terminal(&self, app: &App, network: Network) -> Result<Group> {
        self.vm(app).await?.terminal(app, network).await
    }
}

#[derive(Clone)]
enum PrivateVm {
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
    ) -> Result<vm_worker::Remote> {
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
        task: Task,
    ) -> Result<vm_worker::Remote> {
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
                let group = machine.start(&mut store, scope, "", task, Some(route), "")?;
                Ok(vm_worker::Remote { group, identity })
            }
        }
    }
}

struct Private {
    vm: PrivateVm,
    lease: Option<Group>,
    target: String,
    pins: Vec<String>,
}

impl Private {
    pub async fn open(app: &App, owner: &str, target: &str) -> Result<Self> {
        if target.is_empty() {
            return Ok(Self {
                vm: PrivateVm::Local(Local::private()?),
                lease: None,
                target: String::new(),
                pins: Vec::new(),
            });
        }
        let scope = id()?;
        let mut hosts = {
            let store = app.store()?;
            let user = account(&store.db, owner)?;
            targets::validate(&store.db, &user, target, false)?;
            guest_machines(&store.db, target)?
        };
        if hosts.is_empty() {
            return Err(OFFLINE.into());
        }
        let index = slot(&scope) % hosts.len();
        hosts.rotate_left(index);
        let machine = if target.starts_with("pool:") {
            super::ready_machine(app, hosts.iter()).await?
        } else {
            &hosts[0]
        };
        let (pins, mut lease) = {
            let mut store = app.store()?;
            let user = account(&store.db, owner)?;
            targets::validate(&store.db, &user, target, false)?;
            if !guest_machines(&store.db, target)?.contains(machine) {
                return Err(Error::Session);
            }
            let pins = machine.pins(&store.db)?;
            let lease = machine.private_lease(&mut store, &scope)?;
            (pins, lease)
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
        Ok(Self {
            vm: PrivateVm::Remote {
                machine: Box::new(machine.clone()),
                scope,
            },
            lease: Some(lease),
            target: target.into(),
            pins,
        })
    }

    fn connected(&mut self) -> Result<bool> {
        match &mut self.lease {
            Some(lease) => Ok(lease.0.try_wait().map_err(|_| OFFLINE)?.is_none()),
            None => Ok(true),
        }
    }

    fn authorize(&self, db: &Connection, owner: &str) -> Result<()> {
        let PrivateVm::Remote { machine, .. } = &self.vm else {
            return Ok(());
        };
        let user = account(db, owner)?;
        if targets::validate(db, &user, &self.target, false).is_err()
            || !guest_machines(db, &self.target)?.contains(machine)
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
