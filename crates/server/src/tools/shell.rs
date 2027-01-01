//! Commands run as the chat's unprivileged user inside its disposable guest.
use crate::{Error, Result, goose::Signer, workspace::Group};
use futures_util::future::join_all;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tokio::{io::AsyncReadExt, process::Command};

pub const TOOL: &str = "run_shell";
pub const FRAME_LIMIT: usize = 512 * 1024;
pub const MAX_COMMANDS: usize = 5;
pub const MAX_COMMAND: usize = 16_384;
const OUTPUT_LIMIT: usize = 64 * 1024;
pub(crate) const TIME_LIMIT: Duration = Duration::from_secs(120);
const FAILED: &str = "Der Befehl konnte in der MicroVM nicht ausgeführt werden.";

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Shell {
    Single { command: String },
    Batch { commands: Vec<String> },
}

impl Shell {
    pub fn parse(raw: &str) -> Option<Self> {
        let request: Self = serde_json::from_str(raw).ok()?;
        let commands = request.commands();
        ((1..=MAX_COMMANDS).contains(&commands.len())
            && commands.iter().all(|command| {
                !command.trim().is_empty()
                    && command.len() <= MAX_COMMAND
                    && !command.contains('\0')
            }))
        .then_some(request)
    }

    pub fn commands(&self) -> &[String] {
        match self {
            Self::Single { command } => std::slice::from_ref(command),
            Self::Batch { commands } => commands,
        }
    }

    pub fn arguments(&self) -> Value {
        match self {
            Self::Single { command } => json!({"command":command}),
            Self::Batch { commands } => json!({"commands":commands}),
        }
    }

    pub fn clock_only(&self) -> bool {
        self.commands().iter().all(|command| {
            command.trim().split([';', '\n']).all(|part| {
                matches!(
                    part.split_ascii_whitespace().collect::<Vec<_>>().as_slice(),
                    ["date"] | ["date", "-u" | "--utc" | "-I" | "-Is"]
                )
            })
        })
    }

    pub fn overlaps(&self, arguments: &str) -> bool {
        Self::parse(arguments).is_some_and(|prior| {
            prior
                .commands()
                .iter()
                .any(|old| self.commands().iter().any(|new| old.trim() == new.trim()))
        })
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
    match request {
        Shell::Single { command } => execute_one(&command, identity, inputs, OUTPUT_LIMIT).await,
        Shell::Batch { commands } => {
            let limit = OUTPUT_LIMIT / commands.len();
            let results = join_all(commands.iter().map(|command| async move {
                execute_one(command, identity, inputs, limit)
                    .await
                    .unwrap_or_else(|error| json!({"error":error.message()}))
            }))
            .await;
            Ok(json!({"results":results}))
        }
    }
}

async fn execute_one(
    command: &str,
    identity: Option<&Signer>,
    inputs: Option<&Path>,
    output_limit: usize,
) -> Result<Value> {
    let mut cmd = Command::new("/bin/sh");
    cmd.env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("HOME", "/home/zentrale")
        .env("LANG", "C.UTF-8")
        .args(["-c", "exec /bin/sh -c \"$1\" 2>&1", "shell", command]);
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
            let keep = count.min(output_limit - bytes.len());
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
                json!({"error":"Der Befehl wurde nach 120 Sekunden beendet.",
                    "recovery":"Inspect partial output and workspace changes before continuing in smaller steps.",
                    "output":String::from_utf8_lossy(&bytes),"truncated":clipped}),
            );
        }
    };
    Ok(json!({"output":String::from_utf8_lossy(&bytes),"exitCode":status,"truncated":clipped}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batches_are_bounded_and_pending_commands_match_across_batches() {
        let command = Shell::parse(r#"{"command":"pwd"}"#).unwrap();
        assert!(command.overlaps(r#"{"commands":["ls"," pwd "]}"#));
        assert!(!command.overlaps(r#"{"commands":["ls","date"]}"#));
        assert!(Shell::parse(&json!({"commands":vec!["pwd"; MAX_COMMANDS]}).to_string()).is_some());
        assert!(
            Shell::parse(&json!({"commands":vec!["pwd"; MAX_COMMANDS + 1]}).to_string()).is_none()
        );
        assert!(Shell::parse(r#"{"command":"pwd","commands":["ls"]}"#).is_none());
        assert!(Shell::parse(r#"{"commands":[]}"#).is_none());
    }

    #[test]
    fn clock_probe_excludes_commands_that_do_more_than_read_time() {
        for raw in [
            r#"{"command":"date -u; date"}"#,
            r#"{"commands":["date --utc", "date -Is"]}"#,
        ] {
            assert!(Shell::parse(raw).unwrap().clock_only());
        }
        for raw in [
            r#"{"command":"date > timestamp.txt"}"#,
            r#"{"command":"date; hostname"}"#,
            r#"{"commands":["date", "ls"]}"#,
        ] {
            assert!(!Shell::parse(raw).unwrap().clock_only());
        }
    }
}
