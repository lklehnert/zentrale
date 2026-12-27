//! Commands run as the chat's unprivileged user inside its disposable guest.
use crate::{Error, Result, goose::Signer, workspace::Group};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tokio::{io::AsyncReadExt, process::Command};

pub const TOOL: &str = "run_shell";
pub const FRAME_LIMIT: usize = 512 * 1024;
const OUTPUT_LIMIT: usize = 64 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(120);
const FAILED: &str = "Der Befehl konnte in der MicroVM nicht ausgeführt werden.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shell {
    pub command: String,
}

impl Shell {
    pub fn parse(raw: &str) -> Option<Self> {
        let request: Self = serde_json::from_str(raw).ok()?;
        (!request.command.trim().is_empty()
            && request.command.len() <= 16_384
            && !request.command.contains('\0'))
        .then_some(request)
    }
}

pub async fn execute(
    request: Shell,
    identity: Option<&Signer>,
    inputs: Option<&Path>,
) -> Result<Value> {
    if std::env::var("ZENTRALE_SANDBOX").as_deref() != Ok("microvm") {
        return Err(FAILED.into());
    }
    let mut cmd = Command::new("/bin/sh");
    cmd.env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("HOME", "/home/zentrale")
        .env("LANG", "C.UTF-8")
        .args([
            "-c",
            "exec /bin/sh -c \"$1\" 2>&1",
            "shell",
            &request.command,
        ]);
    if std::env::var("VIRTUAL_ENV").as_deref() == Ok("/opt/zentrale/venv") {
        cmd.env("VIRTUAL_ENV", "/opt/zentrale/venv").env(
            "PATH",
            "/opt/zentrale/venv/bin:/usr/local/bin:/usr/bin:/bin",
        );
    }
    if let Some(identity) = identity {
        identity.for_shell(&mut cmd);
    }
    if let Some(inputs) = inputs {
        cmd.env("ZENTRALE_INPUTS", inputs);
    }
    let mut process = Group::start(cmd, None, FAILED)?;
    process.0.stdin.take();
    let mut output = process.0.stdout.take().ok_or(Error::Internal)?;
    let mut bytes = Vec::new();
    let mut clipped = false;
    let run = async {
        let mut buffer = [0; 4096];
        loop {
            let count = output.read(&mut buffer).await.map_err(|_| FAILED)?;
            if count == 0 {
                break;
            }
            let keep = count.min(OUTPUT_LIMIT - bytes.len());
            clipped |= keep < count;
            bytes.extend_from_slice(&buffer[..keep]);
        }
        process.0.wait().await.map_err(|_| FAILED)
    };
    let status = match tokio::time::timeout(TIME_LIMIT, run).await {
        Ok(status) => status?.code(),
        Err(_) => {
            drop(process);
            return Ok(
                json!({"error":"Command timed out.","output":String::from_utf8_lossy(&bytes),"truncated":clipped}),
            );
        }
    };
    Ok(json!({"output":String::from_utf8_lossy(&bytes),"exitCode":status,"truncated":clipped}))
}
