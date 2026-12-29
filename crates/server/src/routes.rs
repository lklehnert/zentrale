//! Process network routes shared by inference and tools.
use crate::{Network, id, tor, vpn};
use std::io::{Error, Result};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;

pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !matches!(
                (a, b, c),
                (0 | 10 | 127 | 224..=255, _, _)
                    | (100, 64..=127, _)
                    | (169, 254, _)
                    | (172, 16..=31, _)
                    | (192, 0, 0 | 2)
                    | (192, 88, 99)
                    | (192, 168, _)
                    | (198, 18 | 19, _)
                    | (198, 51, 100)
                    | (203, 0, 113)
            )
        }
        IpAddr::V6(ip) => {
            matches!(ip.segments(), [0x2000..=0x3fff, ..])
                && !matches!(
                    ip.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002 | 0x3ffe | 0x3fff, ..]
                )
        }
    }
}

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
    pub vpn: vpn::Controller,
    tor: tor::Tor,
}

impl Routes {
    pub fn new(vpn: vpn::Controller) -> Self {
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
                let route = self.vpn.route().ok_or_else(unavailable)?;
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
                .route()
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

    pub async fn bind_public_web(
        &self,
        network: Network,
        cmd: &mut tokio::process::Command,
        host: &str,
        port: u16,
    ) -> Result<Option<vpn::Tunnel>> {
        match network {
            Network::Vpn => self
                .vpn
                .route()
                .ok_or_else(unavailable)?
                .bind_public(cmd)
                .map(Some),
            // Tor resolves at the exit. Its client rejects internal destinations,
            // and curl can only connect to the Unix proxy on this route.
            Network::Tor => self.bind(network, cmd).await,
            Network::Direct => {
                let absolute = format!("{host}.");
                let mut ips = tokio::net::lookup_host((absolute, port))
                    .await?
                    .map(|addr| addr.ip())
                    .collect::<Vec<_>>();
                if ips.is_empty() || ips.iter().any(|ip| !public_ip(*ip)) {
                    return Err(Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "Non-public web destination",
                    ));
                }
                ips.dedup();
                let addresses = ips
                    .into_iter()
                    .take(16)
                    .map(|ip| match ip {
                        IpAddr::V4(ip) => Ipv4Addr::to_string(&ip),
                        IpAddr::V6(ip) => format!("[{}]", Ipv6Addr::to_string(&ip)),
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                cmd.arg("--resolve")
                    .arg(format!("{host}:{port}:{addresses}"));
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_egress_accepts_public_addresses_only() {
        for address in ["93.184.215.14", "2606:4700::1111"] {
            assert!(public_ip(address.parse().unwrap()), "{address}");
        }
        for address in [
            "0.0.0.0",
            "10.20.30.40",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.17.0.1",
            "192.168.10.1",
            "224.0.0.1",
            "::1",
            "::ffff:127.0.0.1",
            "fc00::1",
            "fe80::1",
            "2001:db8::1",
        ] {
            assert!(!public_ip(address.parse().unwrap()), "{address}");
        }
    }
}
