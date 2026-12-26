//! Signing identity for the lifetime of a single guest process.
use super::*;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use tokio::io::AsyncWriteExt;
use zeroize::Zeroizing;

const FAILED: &str = "Die SSH-Identität konnte in der MicroVM nicht geladen werden.";

#[derive(Clone)]
pub struct Access {
    pub keys: Vec<Zeroizing<Vec<u8>>>,
    pub hosts: String,
}

#[derive(serde::Deserialize)]
pub struct Wire {
    keys: Vec<String>,
    hosts: String,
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
            || !(1..=2).contains(&keys.len())
            || keys.iter().any(|key| key.len() > 16384)
            || wire.hosts.len() > 262144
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
        command
            .env("SSH_AUTH_SOCK", self.directory.join("agent.sock"))
            .env(
                "GIT_SSH_COMMAND",
                format!(
                    "/usr/bin/ssh -F /dev/null -o BatchMode=yes -o StrictHostKeyChecking=yes \
                     -o GlobalKnownHostsFile=/dev/null -o UserKnownHostsFile={}/known_hosts \
                     -o KexAlgorithms=mlkem768x25519-sha256,curve25519-sha256 \
                     -o ForwardAgent=no",
                    self.directory.display()
                ),
            );
    }
}
