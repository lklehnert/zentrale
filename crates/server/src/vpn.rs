//! WireGuard is scoped to the requesting chat. DNS, TCP and retries have
//! no system resolver or direct-network fallback.
use super::*;
use std::net::IpAddr;
use tokio::process::Command;

mod dns;
mod proxy;
mod settings;
mod udp;
pub use proxy::Tunnel;
pub use settings::{Controller, maintain, manage};

#[derive(Clone)]
pub struct Route {
    device: &'static [u8],
    pin: Option<(String, IpAddr)>,
    dns: Option<SocketAddr>,
    changed: Option<tokio::sync::watch::Receiver<()>>,
}

fn invalid() -> std::io::Error {
    std::io::Error::other("VPN connection unavailable")
}

fn valid_ip(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast()
}

impl Route {
    pub fn nameserver(&self) -> Option<IpAddr> {
        self.dns.map(|value| value.ip())
    }

    pub fn configured(url: &str) -> database::Result<Option<Self>> {
        let setting = |key| match env::var(key) {
            Ok(value) => Ok(Some(value)),
            Err(env::VarError::NotPresent) => Ok(None),
            Err(error) => Err(error),
        };
        Self::new(
            url,
            setting("ZENTRALE_VPN_IP")?.as_deref(),
            setting("ZENTRALE_VPN_DNS")?.as_deref(),
        )
    }
    fn new(url: &str, pin: Option<&str>, dns: Option<&str>) -> database::Result<Option<Self>> {
        if pin.is_none() && dns.is_none() {
            return Ok(None);
        }
        let pinned_host = if pin.is_some() {
            let uri = url.parse::<Uri>()?;
            let host = uri.host().ok_or("missing VPN provider")?;
            if uri.scheme_str() != Some("https")
                || !host.contains('.')
                || !host
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.'))
                || !host
                    .rsplit('.')
                    .next()
                    .is_some_and(|s| s.bytes().any(|c| c.is_ascii_alphabetic()))
                || uri.authority().is_none_or(|a| {
                    a.as_str().contains('@') || a.as_str().contains(':') && a.port_u16().is_none()
                })
            {
                return Err("VPN requires an HTTPS provider hostname".into());
            }
            Some(host.to_owned())
        } else {
            None
        };
        let address = |s: &str| {
            s.parse::<IpAddr>()
                .ok()
                .filter(|ip| valid_ip(*ip))
                .ok_or("invalid VPN address")
        };
        Ok(Some(Self {
            device: b"wg0",
            pin: pinned_host.zip(pin.map(address).transpose()?),
            dns: dns
                .map(address)
                .transpose()?
                .map(|ip| SocketAddr::new(ip, 53)),
            changed: None,
        }))
    }
}

fn wireguard(data: &[u8]) -> bool {
    let Ok(items) = serde_json::from_slice::<Vec<Value>>(data) else {
        return false;
    };
    matches!(items.as_slice(),[link] if link["ifname"]=="wg0" && link["linkinfo"]["info_kind"]=="wireguard"
        && link["flags"].as_array().is_some_and(|flags|flags.iter().any(|f| f=="UP")))
}

pub async fn available(private: bool) -> bool {
    if private && !zentrale_worker::swap_disabled() {
        return false;
    }
    let mut command = Command::new("ip");
    if zentrale_worker::egress::Egress::LinkInfo
        .enforce(command.as_std_mut())
        .is_err()
    {
        return false;
    }
    command
        .env_clear()
        .kill_on_drop(true)
        .args(["-details", "-json", "link", "show", "dev", "wg0"]);
    matches!(tokio::time::timeout(Duration::from_secs(2),command.output()).await,
        Ok(Ok(out)) if out.status.success() && wireguard(&out.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires a WireGuard test peer serving DNS and HTTP"]
    async fn curl_resolves_a_hostname_through_wireguard() {
        let url = env::var("ZENTRALE_TEST_VPN_URL").unwrap();
        let route = Route::configured("").unwrap().unwrap();
        assert!(available(false).await);
        let mut curl = endpoint::curl(None).unwrap();
        let _tunnel = route.bind(&mut curl).unwrap();
        let response = curl
            .args(["--max-time", "5", "--url", &url])
            .output()
            .await
            .unwrap();
        assert!(response.status.success());
        assert_eq!(response.stdout, b"WireGuard fixture\n");
    }

    #[test]
    fn protected_route_is_pinned_to_a_live_wireguard_device() {
        let url = "https://api.example.test:8443/chat";
        let route = Route::new(url, Some("2001:db8::1"), Some("10.0.0.53"))
            .unwrap()
            .unwrap();
        assert_eq!(route.device, b"wg0");
        assert_eq!(route.dns.unwrap(), "10.0.0.53:53".parse().unwrap());
        assert_eq!(route.pin.unwrap().0, "api.example.test");
        for url in [
            "http://api.example.test",
            "https://127.0.0.1",
            "https://name@api.example.test",
            "https://api.example.test:65536",
            "https://[::1]",
        ] {
            assert!(Route::new(url, Some("192.0.2.1"), None).is_err())
        }
        for ip in ["127.0.0.1", "::1", "0.0.0.0", "--proxy", "bad.example"] {
            assert!(Route::new(url, Some(ip), None).is_err());
            assert!(Route::new(url, None, Some(ip)).is_err())
        }
        assert!(Route::new("", None, Some("10.0.0.53")).unwrap().is_some());
        let link = r#"[{"ifname":"wg0","flags":["UP"],"linkinfo":{"info_kind":"wireguard"}}]"#;
        assert!(wireguard(link.as_bytes()));
        for bad in [
            link.replace("wg0", "eth0"),
            link.replace("UP", "DOWN"),
            link.replace("wireguard", "dummy"),
        ] {
            assert!(!wireguard(bad.as_bytes()))
        }
    }
}
