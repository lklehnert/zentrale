//! Saved WireGuard configuration. The service talks to the bootstrap helper
//! over an inherited socket and never needs network administration itself.
use super::{Route, available};
use crate::{container, *};
use std::io::{self, Read, Write};
use std::net::IpAddr;
use std::os::unix::net::UnixStream;
use std::sync::RwLock;
use zeroize::Zeroize;

const PROFILE: &str = "outgoing_wireguard";
const INVALID: &str = "invalid WireGuard profile";
const FAILED: &str = "WireGuard network configuration failed";
const UNAVAILABLE: &str = "Die VPN-Steuerung ist nicht verfügbar.";

#[derive(Clone, Deserialize, serde::Serialize)]
struct Saved {
    #[serde(alias = "Profile")]
    profile: String,
    #[serde(alias = "Enabled")]
    enabled: bool,
}

impl Drop for Saved {
    fn drop(&mut self) {
        self.profile.zeroize();
    }
}

struct Active {
    route: Route,
    _changed: watch::Sender<()>,
}

#[derive(Default)]
struct State {
    saved: Option<Saved>,
    control: Option<UnixStream>,
}

pub struct Controller {
    state: Mutex<State>,
    active: RwLock<Option<Active>>,
    external: bool,
}

fn channel() -> io::Result<Option<UnixStream>> {
    let socket = match UnixStream::connect(container::VPN_SOCKET) {
        Ok(socket) => socket,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    if container::peer_uid(&socket) != Some(0) {
        return Err(io::Error::other("invalid WireGuard control socket owner"));
    }
    socket.set_read_timeout(Some(Duration::from_secs(30)))?;
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    Ok(Some(socket))
}

fn apply(socket: &mut UnixStream, profile: &str) -> io::Result<u8> {
    let len = u16::try_from(profile.len()).map_err(|_| io::Error::other(INVALID))?;
    socket.write_all(&len.to_be_bytes())?;
    socket.write_all(profile.as_bytes())?;
    let mut reply = [0];
    socket.read_exact(&mut reply)?;
    Ok(reply[0])
}

impl Controller {
    pub fn unmanaged(route: Option<Route>) -> Self {
        let external = route.is_some();
        let controller = Self {
            state: Mutex::default(),
            active: RwLock::default(),
            external,
        };
        controller.install(route);
        controller
    }

    pub fn load(store: &mut Store, route: Option<Route>) -> database::Result<Self> {
        let mut controller = Self::unmanaged(route);
        let state = controller.state.get_mut().map_err(|_| FAILED)?;
        state.saved = store
            .read(PROFILE)?
            .map(Zeroizing::new)
            .map(|raw| serde_json::from_slice::<Saved>(&raw))
            .transpose()?;
        if controller.restore().is_err() {
            eprintln!("WireGuard helper is not ready");
        }
        Ok(controller)
    }

    fn restore(&self) -> io::Result<()> {
        let mut state = self.state.lock().map_err(|_| io::Error::other(FAILED))?;
        if self.external || state.control.is_some() {
            return Ok(());
        }
        let Some(mut control) = channel()? else {
            return Ok(());
        };
        if let Some(saved) = &state.saved
            && saved.enabled
            && let Some(profile) = container::Profile::parse(&saved.profile)
            && apply(&mut control, &saved.profile)? == 0
        {
            self.install(Some(route_for(profile.dns)));
        }
        state.control = Some(control);
        Ok(())
    }

    pub fn route(&self) -> Option<Route> {
        self.active
            .read()
            .ok()?
            .as_ref()
            .map(|active| active.route.clone())
    }

    fn install(&self, route: Option<Route>) {
        if let Ok(mut current) = self.active.write() {
            *current = route.map(|mut route| {
                let (changed, listen) = watch::channel(());
                route.changed = Some(listen);
                Active {
                    route,
                    _changed: changed,
                }
            });
        }
    }

    fn display(&self, state: &State) -> Value {
        let saved = state.saved.as_ref();
        let enabled = self.external || saved.is_some_and(|s| s.enabled);
        let mode = if self.external {
            "legacy"
        } else if self.route().is_some() {
            "active"
        } else if enabled {
            "blocked"
        } else if state.control.is_none() {
            "unavailable"
        } else {
            "off"
        };
        let profile = saved.and_then(|s| container::Profile::parse(&s.profile));
        json!({"available":state.control.is_some(),"enabled":enabled,"configured":saved.is_some(),
            "state":mode,"endpoint":profile.as_ref().map(|p| p.endpoint.to_string()),
            "dns":profile.as_ref().map(|p|p.dns.to_string()),
            "addresses":profile.map(|p|p.addresses.iter().map(|(ip,bits)|format!("{ip}/{bits}")).collect::<Vec<_>>().join(", "))})
    }

    fn change(&self, app: &App, headers: &HeaderMap, args: &Value) -> Result<Value> {
        let mut state = self.state.lock().map_err(|_| Error::Internal)?;
        if self.external {
            return Err(UNAVAILABLE.into());
        }
        let action = text(args, "action");
        let prior = state.saved.clone();
        let mut next = prior.clone();
        match action {
            "save" | "enable" => {
                let profile = args["profile"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| prior.as_ref().map(|cfg| cfg.profile.clone()))
                    .ok_or(INVALID)?;
                next = Some(Saved {
                    profile,
                    enabled: action == "enable",
                });
            }
            "disable" => {
                if let Some(saved) = &mut next {
                    saved.enabled = false;
                }
            }
            "delete" => next = None,
            _ => return Err(INVALID.into()),
        }
        let profile = next
            .as_ref()
            .map(|saved| {
                if saved.enabled || matches!(action, "save" | "enable") {
                    container::Profile::parse(&saved.profile)
                        .map(Some)
                        .ok_or(INVALID)
                } else {
                    Ok(None)
                }
            })
            .transpose()?
            .flatten();
        let prior_route = self.route();
        let next_raw = next
            .as_ref()
            .filter(|s| s.enabled)
            .map_or("", |s| s.profile.as_str());
        let raw = next
            .as_ref()
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|_| Error::Internal)?
            .map(Zeroizing::new);
        let configure = !next_raw.is_empty() || prior_route.is_some();
        if configure {
            let control = state.control.as_mut().ok_or(UNAVAILABLE)?;
            self.install(None);
            match apply(control, next_raw) {
                Ok(0) => {}
                Ok(1) => {
                    self.install(prior_route);
                    return Err(FAILED.into());
                }
                Ok(_) => return Err(FAILED.into()),
                Err(_) => {
                    state.control = None;
                    return Err(FAILED.into());
                }
            }
        }
        let persisted = (|| {
            let mut store = app.store()?;
            chat::admin(&app.require(&store.db, headers)?)?;
            store
                .with_credential(PROFILE, raw.as_deref().map(Vec::as_slice), |_| Ok(()))
                .map_err(|_| Error::Internal)
        })();
        if let Err(error) = persisted {
            if configure && let Some(control) = state.control.as_mut() {
                let old_raw = prior
                    .as_ref()
                    .filter(|s| s.enabled)
                    .map_or("", |s| s.profile.as_str());
                if apply(control, old_raw).is_ok_and(|code| code == 0) {
                    self.install(prior_route);
                }
            }
            return Err(error);
        }
        self.install(
            profile
                .filter(|_| !next_raw.is_empty())
                .map(|p| route_for(p.dns)),
        );
        state.saved = next;
        app.permissions.send_replace(());
        app.changed.send_replace(());
        Ok(self.display(&state))
    }
}

fn route_for(dns: IpAddr) -> Route {
    Route {
        device: b"wg0",
        pin: None,
        dns: Some(SocketAddr::new(dns, 53)),
        changed: None,
    }
}

pub async fn maintain(app: App) {
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let app = app.clone();
        let _ = blocking(move || app.turns.routes.vpn.restore().map_err(|_| Error::Internal)).await;
    }
}

pub async fn manage(app: &App, headers: HeaderMap, req: Request) -> Result<Value> {
    chat::admin(&app.require(&app.store()?.db, &headers)?)?;
    let vpn = &app.turns.routes.vpn;
    if req.query == "vpnSettings" {
        let state = vpn.state.lock().map_err(|_| Error::Internal)?;
        return Ok(json!({"vpnSettings":vpn.display(&state)}));
    }
    if req.variables["action"] == "probe" {
        let route = vpn.route().ok_or(UNAVAILABLE)?;
        if !available(false).await || route.resolve("example.com").await.is_err() {
            return Err("WireGuard DNS or handshake failed".into());
        }
        chat::admin(&app.require(&app.store()?.db, &headers)?)?;
        return Ok(json!({"configureVpn":{"dns":route.nameserver()}}));
    }
    let app = app.clone();
    blocking(move || {
        let data = app
            .turns
            .routes
            .vpn
            .change(&app, &headers, &req.variables)?;
        Ok(json!({"configureVpn":data}))
    })
    .await
}
