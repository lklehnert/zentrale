//! Process network routes shared by inference and tools.
use crate::{Network, tor, vpn};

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
