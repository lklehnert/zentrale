//! Signing identity for the lifetime of a single guest process.
use super::*;
use std::os::unix::{fs::DirBuilderExt, process::CommandExt};
use std::path::PathBuf;
use tokio::io::AsyncWriteExt;
use zeroize::Zeroizing;

const FAILED: &str = "Die SSH-Identität konnte in der MicroVM nicht geladen werden.";

#[derive(Clone)]
pub struct Access {
    pub keys: Vec<Zeroizing<Vec<u8>>>,
    pub hosts: String,
    pub repositories: Vec<GithubRepository>,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GithubRepository {
    pub name: String,
    pub public_key: String,
}

#[derive(serde::Deserialize)]
pub struct Wire {
    keys: Vec<String>,
    hosts: String,
    #[serde(default)]
    repositories: Vec<GithubRepository>,
}

pub struct Signer {
    directory: PathBuf,
    agent: Option<Child>,
}

impl Drop for Signer {
    fn drop(&mut self) {
        if let Some(agent) = &mut self.agent {
            let _ = agent.start_kill();
        }
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

impl Signer {
    pub async fn start(wire: Wire) -> Result<Self> {
        let keys: Vec<_> = wire.keys.into_iter().map(Zeroizing::new).collect();
        if std::env::var("ZENTRALE_SANDBOX").as_deref() != Ok("microvm")
            || !(1..=18).contains(&keys.len())
            || keys.iter().any(|key| key.len() > 16384)
            || wire.hosts.len() > 262144
            || wire.repositories.len() > 16
        {
            return Err(FAILED.into());
        }
        let directory = PathBuf::from(format!("/dev/shm/zentrale-sign-{}", id()?));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .map_err(|_| FAILED)?;
        let mut signer = Self {
            directory,
            agent: None,
        };
        std::fs::write(signer.directory.join("known_hosts"), wire.hosts).map_err(|_| FAILED)?;
        let github = signer.directory.join("github");
        if !wire.repositories.is_empty() {
            std::fs::create_dir(&github).map_err(|_| FAILED)?;
        }
        for repository in wire.repositories {
            std::fs::write(
                github.join(repository.key_file().ok_or(FAILED)?),
                repository.public_key,
            )
            .map_err(|_| FAILED)?;
        }
        let socket = signer.directory.join("agent.sock");
        let agent = tokio::process::Command::new("/usr/bin/ssh-agent")
            .args(["-D", "-a"])
            .arg(&socket)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| FAILED)?;
        signer.agent = Some(agent);

        tokio::time::timeout(Duration::from_secs(3), async {
            while !socket.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .map_err(|_| FAILED)?;
        for key in keys {
            let mut add = tokio::process::Command::new("/usr/bin/ssh-add")
                .arg("-")
                .env_clear()
                .env("SSH_AUTH_SOCK", &socket)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|_| FAILED)?;
            add.stdin
                .take()
                .ok_or(FAILED)?
                .write_all(key.as_bytes())
                .await
                .map_err(|_| FAILED)?;
            if !add.wait().await.map_err(|_| FAILED)?.success() {
                return Err(FAILED.into());
            }
        }
        Ok(signer)
    }

    pub fn for_shell(&self, command: &mut tokio::process::Command) {
        let binary =
            std::env::current_exe().unwrap_or_else(|_| "/run/zentrale-worker/zentrale".into());
        command
            .env("SSH_AUTH_SOCK", self.directory.join("agent.sock"))
            .env("GIT_SSH_VARIANT", "ssh")
            .env(
                "GIT_SSH_COMMAND",
                format!(
                    "'{}' -git-ssh {}",
                    binary.display().to_string().replace('\'', "'\\''"),
                    self.directory.display()
                ),
            );
    }
}

impl GithubRepository {
    fn key_file(&self) -> Option<String> {
        github_key_file(&self.name)
    }
}

fn github_key_file(name: &str) -> Option<String> {
    let (owner, repo) = name.split_once('/')?;
    let name = repo.strip_suffix(".git").unwrap_or(repo);
    if !config::valid_id(owner)
        || matches!(name, "" | "." | "..")
        || name.len() > 100
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
    {
        return None;
    }
    let path = format!("{owner}/{name}").to_ascii_lowercase();
    Some(format!("github-{}.pub", accounts::digest(&path)))
}

// Git passes the destination and remote Git service as the last two arguments.
fn github_destination(args: &[String]) -> Option<String> {
    let [.., host, command] = args else {
        return None;
    };
    if !matches!(host.as_str(), "git@github.com" | "github.com") {
        return None;
    }
    let (service, repo) = command.split_once(' ')?;
    if !matches!(
        service,
        "git-upload-pack" | "git-receive-pack" | "git-upload-archive"
    ) {
        return None;
    }
    github_key_file(
        repo.strip_prefix('\'')?
            .strip_suffix('\'')?
            .trim_start_matches('/'),
    )
}

pub fn git_ssh() -> database::Result<()> {
    let mut args = env::args().skip(2);
    let directory = PathBuf::from(args.next().ok_or(FAILED)?);
    let args: Vec<_> = args.collect();
    let mut ssh = std::process::Command::new("/usr/bin/ssh");
    ssh.args([
        "-F",
        "/dev/null",
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "GlobalKnownHostsFile=/dev/null",
        "-o",
        "KexAlgorithms=mlkem768x25519-sha256,curve25519-sha256",
        "-o",
        "ForwardAgent=no",
    ])
    .arg("-o")
    .arg(format!(
        "UserKnownHostsFile={}",
        directory.join("known_hosts").display()
    ));
    if let Some(name) = github_destination(&args) {
        let github = directory.join("github");
        let key = github.join(name);
        if key.is_file() {
            ssh.args(["-o", "IdentitiesOnly=yes", "-i"]).arg(key);
        } else if github.is_dir() {
            ssh.args(["-o", "IdentityAgent=none"]);
        }
    }
    Err(ssh.args(args).exec().into())
}

#[test]
fn git_picks_the_key_by_host_and_repository() {
    let route = |host, service: &str| {
        github_destination(&[
            "-o".into(),
            "SendEnv=GIT_PROTOCOL".into(),
            host,
            service.into(),
        ])
    };
    let first = github_key_file("team/one").unwrap();
    let second = github_key_file("team/two").unwrap();
    assert_ne!(first, second);
    assert_eq!(
        route("git@github.com".into(), "git-upload-pack 'Team/One.git'"),
        Some(first)
    );
    assert_eq!(
        route("git@github.com".into(), "git-receive-pack '/team/two'"),
        Some(second)
    );
    assert!(route("git@elsewhere.test".into(), "git-upload-pack 'team/one'").is_none());
    assert!(route("git@github.com".into(), "git-upload-pack 'team/../one'").is_none());
}
