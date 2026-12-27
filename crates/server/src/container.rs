//! Set up an optional per-chat WireGuard route before dropping privileges.
use base64ct::{Base64, Encoding};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use zeroize::Zeroizing;

const PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";
const PROFILE: &str = "/run/secrets/wg.conf";
pub(crate) const MAX_PROFILE: u64 = 16 * 1024;
pub(crate) const VPN_SOCKET: &str = "/run/zentrale-vpn/control";
const INVALID: &str = "Invalid WireGuard profile.";

fn invalid() -> io::Error {
    io::Error::other(INVALID)
}

pub(crate) struct Profile {
    pub addresses: Vec<(IpAddr, u8)>,
    pub dns: IpAddr,
    pub endpoint: SocketAddr,
    mtu: u16,
    peer: Zeroizing<String>,
}

fn ordinary(ip: IpAddr) -> bool {
    !ip.is_unspecified() && !ip.is_loopback() && !ip.is_multicast()
}

fn address(raw: &str) -> Option<(IpAddr, u8)> {
    let (host, prefix) = raw.split_once('/').unwrap_or((raw, ""));
    let host: IpAddr = host.parse().ok()?;
    let max = if host.is_ipv4() { 32 } else { 128 };
    let bits = if raw.contains('/') {
        prefix.parse().ok()?
    } else {
        max
    };
    (bits <= max).then_some((host, bits))
}

fn key(raw: &str) -> Option<&str> {
    let mut bytes = Zeroizing::new([0; 32]);
    let decoded = Base64::decode(raw, bytes.as_mut()).ok()?;
    (decoded.len() == 32 && decoded.iter().any(|byte| *byte != 0)).then_some(raw)
}

impl Profile {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        if raw.len() as u64 > MAX_PROFILE {
            return None;
        }
        type Fields<'a> = BTreeMap<String, &'a str>;
        let mut sections: BTreeMap<&str, Fields> = BTreeMap::new();
        let mut active = "";
        for line in raw.lines() {
            let item = line.split('#').next()?.trim();
            if item.is_empty() || item.starts_with(';') {
                continue;
            }
            if let Some(name) = item.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                if !matches!(name, "Interface" | "Peer")
                    || sections.insert(name, Fields::new()).is_some()
                {
                    return None;
                }
                active = name;
            } else {
                let (name, value) = item.split_once(['=', ':'])?;
                let name = name.trim().to_ascii_lowercase();
                let accepted = match active {
                    "Interface" => matches!(
                        name.as_str(),
                        "privatekey" | "address" | "dns" | "mtu" | "listenport"
                    ),
                    "Peer" => matches!(
                        name.as_str(),
                        "publickey"
                            | "presharedkey"
                            | "allowedips"
                            | "endpoint"
                            | "persistentkeepalive"
                    ),
                    _ => return None,
                };
                if !accepted
                    || sections
                        .get_mut(active)?
                        .insert(name, value.trim())
                        .is_some()
                {
                    return None;
                }
            }
        }
        let interface = sections.get("Interface")?;
        let peer = sections.get("Peer")?;
        let addresses: Vec<_> = interface
            .get("address")?
            .split(',')
            .map(|s| address(s.trim()).filter(|(ip, _)| ordinary(*ip)))
            .collect::<Option<_>>()?;
        let allowed: BTreeSet<_> = peer
            .get("allowedips")?
            .split(',')
            .map(|s| address(s.trim()).filter(|(ip, bits)| ip.is_unspecified() && *bits == 0))
            .collect::<Option<_>>()?;
        if addresses.iter().any(|(ip, _)| {
            !allowed
                .iter()
                .any(|(route, _)| route.is_ipv4() == ip.is_ipv4())
        }) {
            return None;
        }
        let dns: Vec<_> = interface
            .get("dns")?
            .split(',')
            .map(|s| {
                let ip = s.trim().parse::<IpAddr>().ok()?;
                (ordinary(ip)
                    && addresses
                        .iter()
                        .any(|(addr, _)| addr.is_ipv4() == ip.is_ipv4()))
                .then_some(ip)
            })
            .collect::<Option<_>>()?;
        let (host, port) = peer.get("endpoint")?.rsplit_once(':')?;
        let endpoint = SocketAddr::new(
            host.trim_start_matches('[')
                .trim_end_matches(']')
                .parse()
                .ok()?,
            port.parse().ok()?,
        );
        if !ordinary(endpoint.ip()) || endpoint.port() == 0 {
            return None;
        }
        let mtu = interface
            .get("mtu")
            .unwrap_or(&"1420")
            .parse::<u16>()
            .ok()?;
        if mtu < 1280 {
            return None;
        }
        let port = interface
            .get("listenport")
            .unwrap_or(&"0")
            .parse::<u16>()
            .ok()?;
        let keepalive = peer
            .get("persistentkeepalive")
            .unwrap_or(&"25")
            .parse::<u16>()
            .ok()?;
        let routes = allowed
            .iter()
            .map(|(ip, _)| format!("{ip}/0"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut config = Zeroizing::new(format!(
            "[Interface]\nPrivateKey = {}\nFwMark = 51820\nListenPort = {port}\n[Peer]\nPublicKey = {}\nEndpoint = {endpoint}\nAllowedIPs = {routes}\nPersistentKeepalive = {keepalive}\n",
            key(interface.get("privatekey")?)?,
            key(peer.get("publickey")?)?
        ));
        if let Some(raw) = peer.get("presharedkey") {
            config.push_str("PresharedKey = ");
            config.push_str(key(raw)?);
            config.push('\n');
        }
        Some(Self {
            addresses,
            dns: *dns.first()?,
            endpoint,
            mtu,
            peer: config,
        })
    }
}

fn profile() -> io::Result<Option<Profile>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(PROFILE)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.uid() != 0
        || metadata.mode() & 0o077 != 0
        || metadata.len() > MAX_PROFILE
    {
        return Err(invalid());
    }
    let mut raw = Zeroizing::new(String::new());
    file.take(MAX_PROFILE + 1).read_to_string(&mut raw)?;
    if raw.len() as u64 > MAX_PROFILE {
        return Err(invalid());
    }
    Profile::parse(&raw).map(Some).ok_or_else(invalid)
}

fn configure(
    profile: &Profile,
    mut run: impl FnMut(&[&str], Option<&str>) -> io::Result<()>,
) -> io::Result<()> {
    run(&["ip", "link", "add", "wg0", "type", "wireguard"], None)?;
    run(&["wg", "setconf", "wg0", "/dev/stdin"], Some(&profile.peer))?;
    let mut families = BTreeSet::new();
    for (ip, bits) in &profile.addresses {
        run(
            &[
                "ip",
                "address",
                "add",
                &format!("{ip}/{bits}"),
                "dev",
                "wg0",
                "noprefixroute",
            ],
            None,
        )?;
        families.insert(if ip.is_ipv4() { "-4" } else { "-6" });
    }
    run(
        &[
            "ip",
            "link",
            "set",
            "wg0",
            "mtu",
            &profile.mtu.to_string(),
            "up",
        ],
        None,
    )?;
    for family in families {
        run(
            &[
                "ip", family, "route", "add", "default", "dev", "wg0", "table", "51820",
            ],
            None,
        )?;
        run(
            &[
                "ip", family, "rule", "add", "pref", "95", "oif", "wg0", "lookup", "51820",
            ],
            None,
        )?;
    }
    // Keep reverse-path validation on the tunnel even when the main table
    // has no route to a peer. Ordinary sockets use the main table.
    for (ip, _) in &profile.addresses {
        run(
            &[
                "ip",
                if ip.is_ipv4() { "-4" } else { "-6" },
                "rule",
                "add",
                "pref",
                "96",
                "from",
                &ip.to_string(),
                "lookup",
                "51820",
            ],
            None,
        )?;
    }
    Ok(())
}

fn command(args: &[&str], data: Option<&str>) -> io::Result<()> {
    let mut child = Command::new("/usr/bin/timeout")
        .args(["--kill-after=1", "10"])
        .args(args)
        .env_clear()
        .env("PATH", PATH)
        .stdin(if data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let write = data.map(|input| child.stdin.take().unwrap().write_all(input.as_bytes()));
    let success = child.wait()?.success();
    if let Some(result) = write {
        result?;
    }
    if success {
        Ok(())
    } else {
        Err(io::Error::other("WireGuard command failed."))
    }
}

fn remove(profile: &Profile) {
    for (ip, _) in &profile.addresses {
        let family = if ip.is_ipv4() { "-4" } else { "-6" };
        let _ = command(
            &[
                "ip",
                family,
                "rule",
                "del",
                "pref",
                "96",
                "from",
                &ip.to_string(),
                "lookup",
                "51820",
            ],
            None,
        );
        let _ = command(
            &[
                "ip", family, "rule", "del", "pref", "95", "oif", "wg0", "lookup", "51820",
            ],
            None,
        );
    }
    let _ = command(&["ip", "link", "del", "wg0"], None);
}

fn replace(current: &mut Option<Profile>, next: Option<Profile>) -> io::Result<()> {
    if current.is_none() && unsafe { libc::if_nametoindex(c"wg0".as_ptr()) } != 0 {
        return Err(io::Error::other(
            "WireGuard interface is managed externally",
        ));
    }
    if let Some(old) = current.as_ref() {
        remove(old);
    }
    if let Some(next) = next.as_ref()
        && let Err(error) = configure(next, command)
    {
        remove(next);
        if let Some(old) = current.as_ref()
            && configure(old, command).is_err()
        {
            remove(old);
            *current = None;
            return Err(io::Error::other("WireGuard could not be restored"));
        }
        return Err(error);
    }
    *current = next;
    Ok(())
}

fn serve_control(mut stream: UnixStream) -> io::Result<()> {
    let mut current = None;
    let result = (|| {
        loop {
            let mut size = [0; 2];
            match stream.read_exact(&mut size) {
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
                result => result?,
            }
            let size = usize::from(u16::from_be_bytes(size));
            if size as u64 > MAX_PROFILE {
                return Err(invalid());
            }
            let mut bytes = Zeroizing::new(vec![0; size]);
            stream.read_exact(&mut bytes)?;
            let result = if bytes.is_empty() {
                replace(&mut current, None)
            } else {
                std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(Profile::parse)
                    .ok_or_else(invalid)
                    .and_then(|next| replace(&mut current, Some(next)))
            };
            let state = match (result.is_ok(), current.is_some()) {
                (true, _) => 0,
                (false, true) => 1,
                (false, false) => 2,
            };
            stream.write_all(&[state])?;
        }
    })();
    if let Some(profile) = current {
        remove(&profile);
    }
    result
}

pub fn vpn_start() -> io::Result<()> {
    let path = std::path::Path::new(VPN_SOCKET);
    if let Ok(metadata) = path.symlink_metadata() {
        use std::os::unix::fs::FileTypeExt;
        if !metadata.file_type().is_socket()
            || metadata.uid() != 10001
            || metadata.mode() & 0o077 != 0
        {
            return Err(io::Error::other("invalid WireGuard helper socket"));
        }
        match UnixStream::connect(path) {
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                std::fs::remove_file(path)?
            }
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Ok(()),
            Err(error) => return Err(error),
        }
    }
    let listener = {
        // The socket lives in a root-owned tmpfs and starts private.
        unsafe {
            libc::umask(0o177);
        }
        UnixListener::bind(path)?
    };
    std::os::unix::fs::chown(path, Some(10001), Some(10001))?;
    let started = Command::new("/usr/bin/setpriv")
        .args([
            "--bounding-set=-all,+net_admin",
            "--inh-caps=-all",
            "--ambient-caps=-all",
            "--no-new-privs",
            "--",
        ])
        .arg(env::current_exe()?)
        .arg("-vpn-control")
        .stdin(Stdio::from(OwnedFd::from(listener)))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_clear()
        .spawn();
    if let Err(error) = started {
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

pub fn vpn_control() -> io::Result<()> {
    // The launcher passes the already bound listener as stdin. The socket
    // is private to UID 10001, whose credential is also checked on accept.
    let listener = unsafe { UnixListener::from_raw_fd(0) };
    for stream in listener.incoming() {
        let stream = stream?;
        if peer_uid(&stream) == Some(10001) {
            let _ = serve_control(stream);
        }
    }
    Ok(())
}

pub(crate) fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut credentials = std::mem::MaybeUninit::<libc::ucred>::uninit();
    let mut size = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            credentials.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if result == 0 && size as usize == std::mem::size_of::<libc::ucred>() {
        Some(unsafe { credentials.assume_init() }.uid)
    } else {
        None
    }
}

pub fn start() -> super::database::Result<()> {
    // Bootstrap runs before the Tokio runtime and execs the service.
    let elevated = unsafe {
        libc::umask(0o077);
        libc::geteuid() == 0
    };
    if env::var("ZENTRALE_MANAGE_VPN").as_deref() == Ok("1") {
        let status = std::fs::read_to_string("/proc/self/status")?;
        let value = |key| {
            status
                .lines()
                .find_map(|line| line.strip_prefix(key))
                .map(str::trim)
        };
        if unsafe { libc::geteuid() } != 10001
            || value("NoNewPrivs:") != Some("1")
            || ["CapInh:", "CapPrm:", "CapEff:", "CapAmb:"]
                .into_iter()
                .any(|key| !value(key).is_some_and(|bits| u64::from_str_radix(bits, 16) == Ok(0)))
        {
            return Err(
                "The Zentrale service needs UID 10001 without process capabilities.".into(),
            );
        }
    }
    let profile = profile().map_err(|_| "WireGuard setup failed. Check profile permissions.")?;
    if profile.is_some() && !elevated {
        return Err("WireGuard setup needs a root entrypoint with NET_ADMIN.".into());
    }
    let mut args = env::args_os().skip(2);
    let executable = args.next().ok_or("Missing container command.")?;
    let mut cmd = if elevated {
        let mut cmd = Command::new("/usr/bin/setpriv");
        cmd.args([
            "--reuid=10001",
            "--regid=10001",
            "--keep-groups",
            "--bounding-set=-all",
            "--inh-caps=-all",
            "--ambient-caps=-all",
            "--no-new-privs",
            "--",
        ])
        .arg(executable);
        cmd
    } else {
        Command::new(executable)
    };
    if let Some(profile) = profile {
        configure(&profile, command)
            .map_err(|_| "WireGuard setup failed. Check the profile and kernel support.")?;
        cmd.env("ZENTRALE_VPN_DNS", profile.dns.to_string());
    }
    cmd.env("HOME", "/data").args(args);
    Err(cmd.exec().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> String {
        let key = Base64::encode_string(&[1; 32]);
        format!(
            "[Interface]\nPrivateKey = {key}\nAddress = 10.1.0.2/32, fd00::2/128\nDNS = fd00::1\n[Peer]\nPublicKey = {key}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = [2001:db8::1]:51820\n"
        )
    }

    #[test]
    fn only_sockets_bound_to_wireguard_use_its_routes() {
        let profile = Profile::parse(&example()).unwrap();
        assert_eq!(profile.dns.to_string(), "fd00::1");
        let mut calls = Vec::new();
        configure(&profile, |args, data| {
            assert_eq!(data.is_some(), args[0] == "wg");
            calls.push(args.join(" "));
            Ok(())
        })
        .unwrap();
        assert!(calls.contains(&"ip -4 rule add pref 96 from 10.1.0.2 lookup 51820".into()));
        assert!(calls.contains(&"ip -6 rule add pref 96 from fd00::2 lookup 51820".into()));
        for version in ["-4", "-6"] {
            assert!(calls.contains(&format!(
                "ip {version} rule add pref 95 oif wg0 lookup 51820"
            )));
            assert!(calls.contains(&format!(
                "ip {version} route add default dev wg0 table 51820"
            )));
        }
    }

    #[test]
    fn rejects_profile_hooks_and_missing_or_local_routes() {
        let config = example();
        for invalid in [
            config.replace("DNS = fd00::1", "DNS = ::1"),
            config.replace("fd00::2/128", "10.1.0.3/32"),
            config.replace("0.0.0.0/0, ::/0", "0.0.0.0/0"),
            config.replace("[2001:db8::1]:51820", "wg.example:51820"),
            config.replace("[Peer]", "PostUp = something\n[Peer]"),
            format!("{config}\n[Peer]\n"),
        ] {
            assert!(Profile::parse(&invalid).is_none());
        }
    }
}
