//! Only operator-pinned SSH endpoints and explicitly admitted Git origins.
//! Never inherit the service's SSH agent, Git configuration, proxy or secrets.
use super::*;
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    process::Stdio,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
};
use zentrale_engine::access::Repository;

const BAD: &str = "Ungültige Git-Adresse oder SSH-Verbindung.";
const TRUST: &str =
    "SSH-Hostschlüssel fehlt. Bitte unter SSH-Schlüssel den Host prüfen und hinzufügen.";
const LIMIT: &str = "Das Repository ist zu groß.";
pub const MAX_PACK: usize = 64 * 1024 * 1024;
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

pub fn origin(url: &str, check_allowlist: bool) -> Result<Option<Host>> {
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
    let allow = env::var("ZENTRALE_GIT_HOSTS")
        .unwrap_or_else(|_| "github.com,gitlab.com,codeberg.org,bitbucket.org".into());
    if check_allowlist
        && !allow
            .split(',')
            .any(|h| h.trim().eq_ignore_ascii_case(authority))
    {
        return Err("Dieser HTTPS-Git-Host ist nicht freigegeben.".into());
    }
    Ok(None)
}

pub fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub struct Scratch(pub PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_err() {
            eprintln!("unable to release temporary Git snapshot")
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
    pub fn keys(&self, store: &mut Store, agent: &str) -> Result<()> {
        self.write(
            "identity",
            &identity::secret(store, agent, false, true)?.ok_or(chat::GONE)?,
        )?;
        if let Some(extra) = identity::secret(store, agent, true, false)? {
            self.write("compatible", &extra)?;
        }
        Ok(())
    }
    pub fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .env("HOME", &self.0)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_LITERAL_PATHSPECS", "1")
            .current_dir(&self.0);
        cmd
    }
    // Require an explicit entry for this host and port before opening a socket.
    // OpenSSH itself checks the signature and negotiated key against this file.
    pub(super) fn pins(host: &Host, db: &Connection, owner: &str) -> Result<String> {
        let alias = host.alias();
        let mut known = String::new();
        if let Some(path) = env::var_os("ZENTRALE_KNOWN_HOSTS") {
            for line in fs::read_to_string(path).map_err(|_| TRUST)?.lines() {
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
            return Err(TRUST.into());
        }
        Ok(known)
    }
    pub fn check_pins(&self, db: &Connection, owner: &str, host: &Host) -> Result<()> {
        if Self::pins(host, db, owner)?
            != fs::read_to_string(self.0.join("known_hosts")).map_err(|_| TRUST)?
        {
            return Err(TRUST.into());
        }
        Ok(())
    }
    pub fn ssh(
        &self,
        host: &Host,
        db: &Connection,
        owner: &str,
        hops: &[(Host, u64)],
    ) -> Result<Vec<String>> {
        let dir = self.0.to_str().ok_or(Error::Internal)?;
        let mut known = Self::pins(host, db, owner)?;
        let mut config = format!(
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
UserKnownHostsFile {dir}/known_hosts
"#
        );
        // Every hop has its own identity. OpenSSH propagates -F through -J.
        // Generate only fixed local aliases and validated host/user fields.
        let mut jumps = Vec::new();
        for (i, (peer, _)) in hops.iter().enumerate() {
            known.push_str(&Self::pins(peer, db, owner)?);
            jumps.push(format!("hop-{i}"));
            config.push_str(&format!(
                "Host hop-{i}\nHostName {}\nPort {}\nUser {}\nIdentityFile {dir}/hop-{i}\n",
                peer.name, peer.port, peer.user
            ));
        }
        let selector = if hops.is_empty() { "*" } else { "destination" };
        config.push_str(&format!(
            "Host {selector}\nHostName {}\nPort {}\nUser {}\nIdentityFile {dir}/identity\n",
            host.name, host.port, host.user
        ));
        if self.0.join("compatible").exists() {
            config.push_str(&format!("IdentityFile {dir}/compatible\n"));
        }
        self.write("known_hosts", known.as_bytes())?;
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
            // SAFETY: this live child leads its own group. Stop Git's SSH and
            // pack helpers too when steering or a timeout drops the future.
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
            }
        }
    }
}

pub async fn run(cmd: Command, input: &[u8], limit: usize, why: &'static str) -> Result<Vec<u8>> {
    run_with_timeout(cmd, input, limit, why, COMMAND_TIMEOUT).await
}

pub(super) async fn run_with_timeout(
    mut cmd: Command,
    input: &[u8],
    limit: usize,
    why: &'static str,
    timeout: Duration,
) -> Result<Vec<u8>> {
    let work = async {
        // SAFETY: only the async-signal-safe setrlimit syscall runs after fork.
        unsafe {
            cmd.pre_exec(|| {
                let cap = libc::rlimit {
                    rlim_cur: MAX_PACK as _,
                    rlim_max: MAX_PACK as _,
                };
                if libc::setrlimit(libc::RLIMIT_FSIZE, &cap) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = Group::start(cmd, None, why)?;
        let mut stdin = child.0.stdin.take().ok_or(Error::Internal)?;
        let mut stdout = child
            .0
            .stdout
            .take()
            .ok_or(Error::Internal)?
            .take(limit as u64 + 1);
        let mut bytes = Vec::new();
        let write = async move { stdin.write_all(input).await.map_err(|_| why) };
        let read = async {
            stdout.read_to_end(&mut bytes).await.map_err(|_| why)?;
            if bytes.len() > limit {
                return Err(LIMIT);
            }
            Ok(())
        };
        tokio::try_join!(write, read)?;
        if !child.0.wait().await.map_err(|_| why)?.success() {
            return Err(why.into());
        }
        Ok(bytes)
    };
    tokio::time::timeout(timeout, work)
        .await
        .map_err(|_| "Zeitlimit für die Git-Anfrage erreicht.")?
}
