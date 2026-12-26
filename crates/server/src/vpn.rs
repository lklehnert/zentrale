//! Only explicitly protected requests use this route. The operator supplies
//! a WireGuard device and the provider address. No resolver or direct fallback.
use super::*;
use std::net::IpAddr;
use tokio::process::Command;

pub struct Route(String);
impl Route {
    pub fn new(url: &str, address: &str) -> database::Result<Self> {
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
        let ip = match address.parse::<IpAddr>()? {
            ip if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() => {
                return Err("invalid VPN destination".into());
            }
            IpAddr::V6(v) => format!("[{v}]"),
            IpAddr::V4(v) => v.to_string(),
        };
        Ok(Self(format!(
            "{host}:{}:{ip}",
            uri.port_u16().unwrap_or(443)
        )))
    }
    pub fn bind(&self, cmd: &mut Command) -> std::io::Result<()> {
        cmd.args(["--resolve", &self.0]);
        zentrale_worker::egress::Egress::WireGuard.enforce(cmd.as_std_mut())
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
    #[test]
    fn protected_route_is_pinned_to_a_live_wireguard_device() {
        let mut cmd = Command::new("curl");
        Route::new("https://api.example.test:8443/chat", "2001:db8::1")
            .unwrap()
            .bind(&mut cmd)
            .unwrap();
        assert!(
            cmd.as_std()
                .get_args()
                .eq(["--resolve", "api.example.test:8443:[2001:db8::1]"])
        );
        for url in [
            "http://api.example.test",
            "https://127.0.0.1",
            "https://name@api.example.test",
            "https://api.example.test:65536",
            "https://[::1]",
        ] {
            assert!(Route::new(url, "192.0.2.1").is_err())
        }
        for ip in ["127.0.0.1", "::1", "0.0.0.0", "--proxy", "bad.example"] {
            assert!(Route::new("https://api.example.test", ip).is_err())
        }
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
