//! Only operator-pinned SSH endpoints and explicitly admitted Git origins.
//! Run worker SSH without inheriting the service’s configuration or agent.
use super::*;
use base64ct::{Base64, Encoding};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    process::Stdio,
};
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
};
use zentrale_engine::access::Repository;

const BAD: &str = "Ungültige Git-Adresse oder SSH-Verbindung.";
pub(super) const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub struct Host {
    pub name: String,
    pub port: u16,
    pub user: String,
}

impl Host {
    pub fn new(name: &str, port: u16, user: &str) -> Result<Self> {
        if port == 0 || !config::valid_id(user) || !hostname(name) {
            return Err(BAD.into());
        }
        Ok(Self {
            name: name.into(),
            port,
            user: user.into(),
        })
    }
    pub(super) fn alias(&self) -> String {
        if self.port == 22 {
            self.name.clone()
        } else {
            format!("[{}]:{}", self.name, self.port)
        }
    }
}

fn hostname(name: &str) -> bool {
    name.len() <= 253
        && name.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

pub fn origin(url: &str) -> Result<Option<Host>> {
    let source = Repository::parse(url).ok_or(BAD)?;
    let (authority, path) = if let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("ssh://"))
    {
        rest.split_once('/').ok_or(BAD)?
    } else {
        url.split_once(':').ok_or(BAD)?
    };
    if !path.trim_start_matches('/').split('/').all(|p| {
        !matches!(p, "" | "." | "..")
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.+~".contains(&b))
    }) {
        return Err(BAD.into());
    }
    let (user, host) = authority.split_once('@').unwrap_or(("git", authority));
    let (name, port) = match host.split_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().map_err(|_| BAD)?),
        None => (host, if source.is_ssh() { 22 } else { 443 }),
    };
    let peer = Host::new(name, port, user)?;
    if source.is_ssh() {
        return Ok(Some(peer));
    }
    Ok(None)
}

pub fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub(crate) fn known_hosts(value: &Value) -> Result<()> {
    let bad = "known_hosts erwartet öffentliche OpenSSH-Hostschlüssel oder CA-Einträge.";
    let Some(value) = value.as_str().or_else(|| value.is_null().then_some("")) else {
        return Err(bad.into());
    };
    for line in value
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let mut fields = line.split_ascii_whitespace();
        let hosts = match fields.next() {
            Some("@cert-authority" | "@revoked") => fields.next(),
            hosts => hosts.filter(|hosts| !hosts.starts_with('@')),
        }
        .ok_or(bad)?;
        if hosts.chars().any(char::is_control) || hosts.split(',').any(str::is_empty) {
            return Err(bad.into());
        }
        let algorithm = fields.next().ok_or(bad)?;
        let key = Base64::decode_vec(fields.next().ok_or(bad)?).map_err(|_| bad)?;
        let len = (algorithm.len() as u32).to_be_bytes();
        if !matches!(
            algorithm,
            "ssh-ed25519"
                | "ssh-rsa"
                | "ssh-mldsa44-ed25519"
                | "ecdsa-sha2-nistp256"
                | "ecdsa-sha2-nistp384"
                | "ecdsa-sha2-nistp521"
                | "sk-ssh-ed25519@openssh.com"
                | "sk-ecdsa-sha2-nistp256@openssh.com"
        ) || !key.starts_with(&len)
            || !key[4..].starts_with(algorithm.as_bytes())
            || key.len() <= 4 + algorithm.len()
        {
            return Err(bad.into());
        }
    }
    Ok(())
}

pub(crate) fn legacy_host_trust(db: &Connection, value: &Value) -> Result<String> {
    let port = value["port"]
        .as_u64()
        .unwrap_or(22)
        .try_into()
        .map_err(|_| BAD)?;
    let host = Host::new(text(value, "host"), port, text(value, "user"))?;
    match Scratch::pins(&host, db, text(value, "ownerId")) {
        Err(Error::MissingSshHostKey(_)) => Ok(String::new()),
        result => result,
    }
}

pub struct Scratch(pub PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_err() {
            eprintln!("unable to release temporary SSH configuration")
        }
    }
}
impl Scratch {
    pub fn new() -> Result<Self> {
        let dir = PathBuf::from(format!("/tmp/zentrale-git-{}", id()?));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|_| Error::Internal)?;
        Ok(Self(dir))
    }
    pub(super) fn write(&self, file: &str, bytes: &[u8]) -> Result<()> {
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(self.0.join(file))
            .and_then(|mut f| f.write_all(bytes))
            .map_err(|_| Error::Internal)
    }
    pub fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .env("HOME", &self.0)
            .current_dir(&self.0);
        cmd
    }
    // Require an explicit entry for this host and port before opening a socket.
    // OpenSSH itself checks the signature and negotiated key against this file.
    pub(super) fn pins(host: &Host, db: &Connection, owner: &str) -> Result<String> {
        let alias = host.alias();
        let mut known = String::new();
        if let Some(path) = env::var_os("ZENTRALE_KNOWN_HOSTS") {
            for line in fs::read_to_string(path)
                .map_err(|_| "Die konfigurierte Datei für SSH-Hostschlüssel ist nicht lesbar.")?
                .lines()
            {
                if line
                    .split_whitespace()
                    .next()
                    .is_some_and(|names| names.split(',').any(|name| name == alias))
                {
                    known.push_str(line);
                    known.push('\n');
                }
            }
        }
        let mut pins=db.prepare("SELECT data->>'publicKey' FROM targets WHERE kind='agent_ssh_host' AND id LIKE 'native-ssh/%' AND owner_id=? AND data->>'name'=?")?;
        for line in pins.query_map(params![owner, alias], |r| r.get::<_, String>(0))? {
            known.push_str(&line?);
            known.push('\n');
        }
        if known.is_empty() {
            return Err(Error::MissingSshHostKey(alias));
        }
        Ok(known)
    }
    pub(super) fn ssh(
        &self,
        host: &Host,
        hops: &[(Host, Value)],
        pins: &[String],
    ) -> Result<Vec<String>> {
        let dir = self.0.to_str().ok_or(Error::Internal)?;
        let (destination, hop_pins) = pins.split_last().ok_or(Error::Internal)?;
        let mut config = String::from(
            r#"Host *
BatchMode yes
KexAlgorithms mlkem768x25519-sha256,curve25519-sha256,curve25519-sha256@libssh.org
IdentitiesOnly yes
IdentityAgent none
ClearAllForwardings yes
StrictHostKeyChecking yes
GlobalKnownHostsFile /dev/null
ConnectTimeout 8
ServerAliveInterval 15
ServerAliveCountMax 2
UpdateHostKeys no
"#,
        );
        // Every hop has its own identity. OpenSSH propagates -F through -J.
        // Generate only fixed local aliases and validated host/user fields.
        let mut jumps = Vec::new();
        for (i, ((peer, _), known)) in hops.iter().zip(hop_pins.iter()).enumerate() {
            self.write(&format!("known_hop_{i}"), known.as_bytes())?;
            jumps.push(format!("hop-{i}"));
            config.push_str(&format!(
                "Host hop-{i}\nHostName {}\nPort {}\nUser {}\nUserKnownHostsFile {dir}/known_hop_{i}\n",
                peer.name, peer.port, peer.user
            ));
            self.identity_files(&mut config, dir, &format!("hop-{i}"));
        }
        config.push_str(&format!(
            "Host destination\nHostName {}\nPort {}\nUser {}\nUserKnownHostsFile {dir}/known_hosts\n",
            host.name, host.port, host.user
        ));
        self.identity_files(&mut config, dir, "identity");
        self.write("known_hosts", destination.as_bytes())?;
        self.write("config", config.as_bytes())?;
        let mut args = vec![
            env::var("ZENTRALE_SSH").unwrap_or_else(|_| "/usr/bin/ssh".into()),
            "-F".into(),
            format!("{dir}/config"),
            "-T".into(),
        ];
        if !jumps.is_empty() {
            args.extend(["-J".into(), jumps.join(",")]);
        }
        Ok(args)
    }

    fn identity_files(&self, config: &mut String, dir: &str, stem: &str) {
        config.push_str(&format!("IdentityFile {dir}/{stem}\n"));
        for suffix in ["-compatible", "-previous", "-previous-compatible"] {
            let file = format!("{stem}{suffix}");
            if self.0.join(&file).is_file() {
                config.push_str(&format!("IdentityFile {dir}/{file}\n"));
            }
        }
    }
}

pub(crate) struct Group(pub Child, Option<Scratch>, Option<routes::GuestNetwork>);
impl Group {
    pub fn start(mut cmd: Command, dir: Option<Scratch>, why: &'static str) -> Result<Self> {
        let child = cmd
            .process_group(0)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| why)?;
        Ok(Self(child, dir, None))
    }
    pub fn with_network(mut self, network: Option<routes::GuestNetwork>) -> Self {
        self.2 = network;
        self
    }

    pub fn authenticated(&mut self) {
        self.1.take();
    }
}
impl Drop for Group {
    fn drop(&mut self) {
        if let Some(pid) = self.0.id() {
            // SAFETY: this live child leads its own process group.
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
            }
        }
    }
}

pub async fn run(cmd: Command, limit: usize, why: &'static str) -> Result<Vec<u8>> {
    run_with_timeout(cmd, limit, why, COMMAND_TIMEOUT).await
}

pub(super) async fn run_with_timeout(
    cmd: Command,
    limit: usize,
    why: &'static str,
    timeout: Duration,
) -> Result<Vec<u8>> {
    let work = async {
        let mut child = Group::start(cmd, None, why)?;
        child.0.stdin.take();
        let mut stdout = child
            .0
            .stdout
            .take()
            .ok_or(Error::Internal)?
            .take(limit as u64 + 1);
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).await.map_err(|_| why)?;
        if bytes.len() > limit || !child.0.wait().await.map_err(|_| why)?.success() {
            return Err(why.into());
        }
        Ok(bytes)
    };
    tokio::time::timeout(timeout, work)
        .await
        .map_err(|_| "Zeitlimit für die SSH-Anfrage erreicht.")?
}
