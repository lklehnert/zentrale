//! Process network routes shared by inference and tools.
use crate::{Network, id, tor, vpn};
use std::io::{Error, Result};
use std::path::PathBuf;

// The remote VM gets one explicit relay endpoint, with no view of the
// server's network namespace or provider credentials.
pub struct GuestNetwork {
    pub socket: PathBuf,
    pub remote: String,
    pub argument: String,
    pub username: String,
    _vpn: Option<vpn::Tunnel>,
}

impl GuestNetwork {
    pub fn forwarding(&self) -> String {
        format!("{}:{}", self.remote, self.socket.display())
    }
}

fn unavailable() -> Error {
    Error::other("guest network unavailable")
}

pub struct Routes {
    pub vpn: Option<vpn::Route>,
    tor: tor::Tor,
}

impl Routes {
    pub fn new(vpn: Option<vpn::Route>) -> Self {
        Self {
            vpn,
            tor: tor::Tor::default(),
        }
    }
    pub async fn guest(&self, network: Network) -> Result<Option<GuestNetwork>> {
        let identity = id().map_err(|_| unavailable())?;
        let (socket, argument, tunnel) = match network {
            Network::Direct => return Ok(None),
            Network::Vpn => {
                let route = self.vpn.as_ref().ok_or_else(unavailable)?;
                let dns = route.nameserver().ok_or_else(unavailable)?;
                if !vpn::available(false).await {
                    return Err(unavailable());
                }
                let tunnel = route.listen()?;
                (tunnel.socket(), format!("vpn,{dns}"), Some(tunnel))
            }
            Network::Tor => (self.tor.socket().await?, format!("tor,{identity}"), None),
        };
        Ok(Some(GuestNetwork {
            socket,
            argument,
            username: if network == Network::Tor {
                identity.clone()
            } else {
                String::new()
            },
            _vpn: tunnel,
            remote: format!("/dev/shm/zentrale-net-{identity}.sock"),
        }))
    }

    pub async fn bind(
        &self,
        network: Network,
        cmd: &mut tokio::process::Command,
    ) -> std::io::Result<Option<vpn::Tunnel>> {
        match network {
            Network::Direct => Ok(None),
            Network::Vpn => self
                .vpn
                .as_ref()
                .ok_or_else(|| std::io::Error::other("VPN connection unavailable"))?
                .bind(cmd)
                .map(Some),
            Network::Tor => {
                cmd.args(["--connect-timeout", "120"]);
                self.tor.bind(cmd).await?;
                Ok(None)
            }
        }
    }
}
