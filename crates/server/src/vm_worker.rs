//! A leased MicroVM executes commands and reads workspace files.
use super::*;
use base64ct::{Base64, Encoding};
use goose::{GithubRepository, GuestIdentity, Signer};
use serde::Serialize;
use std::io::{BufRead, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use workspace::Group;
use zentrale_engine::attachments;

const OFFLINE: &str =
    "Die MicroVM konnte nicht verbunden werden. SSH und Worker-Installation prüfen.";
pub const REPORT_TIMEOUT: &str = "Die MicroVM hat das Ergebnis nicht rechtzeitig bestätigt.";
const INPUT_TIMEOUT: &str = "Die Übertragung der Anhänge zur MicroVM hat zu lange gedauert. Sende weniger oder kleinere Dateien.";
const INVALID: &str = "Die MicroVM hat eine ungültige Werkzeugnachricht gesendet.";
const FAILED: &str = "Der MicroVM-Worker wurde unterbrochen.";
const LIMIT: usize = 8 * 1024 * 1024;
const FILE_CHUNK: usize = 256 * 1024;
const NO_FILE: u32 = u32::MAX;
const READY: &[u8] = b"zentrale-vm-v2\n";
const BATCH_READY: &[u8] = b"zentrale-vm-b2\n";
pub const VERSION: &str = "Zentrale MicroVM worker v2";

pub struct Session {
    worker: Group,
    shell_batches: bool,
}

pub struct Remote {
    pub group: Group,
    pub identity: Option<GuestIdentity>,
}

#[derive(serde::Serialize)]
struct Start<'a> {
    shell_batches: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    identity: Option<Identity<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    files: Vec<&'a files::Entry>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Operation<T> {
    name: T,
    arguments: T,
}

#[derive(serde::Serialize)]
struct Identity<'a> {
    keys: Vec<&'a str>,
    hosts: &'a str,
    repositories: &'a [GithubRepository],
}

impl Session {
    pub async fn start(
        Remote {
            group: mut worker,
            identity,
        }: Remote,
        inputs: &files::Inputs,
    ) -> Result<Self> {
        tokio::time::timeout(workspace::VM_START, ack(&mut worker, false))
            .await
            .map_err(|_| OFFLINE)??;
        worker.authenticated();
        let identity = identity
            .as_ref()
            .map(|auth| -> Result<_> {
                let keys = auth
                    .keys
                    .iter()
                    .map(|k| std::str::from_utf8(k))
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(|_| Error::Internal)?;
                Ok(Identity {
                    keys,
                    hosts: &auth.hosts,
                    repositories: &auth.repositories,
                })
            })
            .transpose()?;
        let files: Vec<_> = inputs.iter().map(|(entry, _)| entry).collect();
        // Allow slow, progressing uploads up to the turn limit. A stuck
        // connection should fail promptly even for a large set of inputs.
        let has_files = !files.is_empty();
        let timeout = Duration::from_secs(if has_files { 300 } else { 45 });
        let shell_batches = tokio::time::timeout(timeout, async {
            write_frame(
                &mut worker,
                Start {
                    shell_batches: true,
                    identity,
                    files,
                },
            )
            .await?;
            for (_, file) in inputs.iter() {
                for bytes in file.bytes().chunks(FILE_CHUNK) {
                    let chunk = Zeroizing::new(Base64::encode_string(bytes));
                    tokio::time::timeout(
                        Duration::from_secs(45),
                        write_frame(&mut worker, chunk.as_str()),
                    )
                    .await
                    .map_err(|_| INPUT_TIMEOUT)??;
                }
            }
            ack(&mut worker, true).await
        })
        .await
        .map_err(|_| if has_files { INPUT_TIMEOUT } else { OFFLINE })??;
        Ok(Self {
            worker,
            shell_batches,
        })
    }

    pub async fn closed(&mut self) {
        // wait() closes the child's stdin. Watch the read side instead.
        if let Some(output) = self.worker.0.stdout.as_mut() {
            let _ = output.read_u8().await;
        }
    }

    pub async fn close(mut self) {
        self.worker.0.stdin.take();
        let _ = tokio::time::timeout(Duration::from_secs(10), self.worker.0.wait()).await;
    }

    pub async fn execute(
        &mut self,
        command: &tools::shell::Shell,
        arguments: &str,
    ) -> Result<Value> {
        if matches!(command, tools::shell::Shell::Batch { .. }) && !self.shell_batches {
            return Ok(
                json!({"error":"Die parallele Befehlsausführung erfordert einen aktuellen MicroVM-Worker."}),
            );
        }
        let bytes = self
            .report(tools::shell::TOOL, arguments, tools::shell::FRAME_LIMIT)
            .await?
            .ok_or(INVALID)?;
        let output: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if let tools::shell::Shell::Batch { commands } = command
            && !output["results"]
                .as_array()
                .is_some_and(|results| results.len() == commands.len())
        {
            return Err(INVALID.into());
        }
        Ok(output)
    }

    pub async fn file(&mut self, arguments: &str) -> Result<Option<Vec<u8>>> {
        self.report(tools::DELIVER, arguments, tools::delivery::LIMIT)
            .await
    }

    async fn report(
        &mut self,
        name: &str,
        arguments: &str,
        limit: usize,
    ) -> Result<Option<Vec<u8>>> {
        let ssh = &mut self.worker;
        let report = async {
            write_frame(ssh, Operation { name, arguments }).await?;
            let stdout = ssh.0.stdout.as_mut().ok_or(OFFLINE)?;
            let len = stdout.read_u32().await.map_err(|_| OFFLINE)?;
            let bytes = if len == NO_FILE {
                None
            } else if len as usize > limit {
                return Err(INVALID.into());
            } else {
                let mut bytes = vec![0; len as usize];
                stdout.read_exact(&mut bytes).await.map_err(|_| OFFLINE)?;
                Some(bytes)
            };
            Ok(bytes)
        };
        // Let the worker terminate the process group and return partial
        // output before the host classifies the outcome as unknown.
        let timeout = tools::shell::TIME_LIMIT + Duration::from_secs(30);
        tokio::time::timeout(timeout, report)
            .await
            .map_err(|_| REPORT_TIMEOUT)?
    }
}

async fn write_frame(ssh: &mut Group, frame: impl serde::Serialize) -> Result<()> {
    let mut line = Zeroizing::new(Vec::new());
    serde_json::to_writer(&mut *line, &frame).map_err(|_| INVALID)?;
    line.push(b'\n');
    if line.len() > LIMIT {
        return Err(INVALID.into());
    }
    ssh.0
        .stdin
        .as_mut()
        .ok_or(OFFLINE)?
        .write_all(&line)
        .await
        .map_err(|_| OFFLINE.into())
}

async fn ack(ssh: &mut Group, accept_batches: bool) -> Result<bool> {
    let mut ack = [0; READY.len()];
    ssh.0
        .stdout
        .as_mut()
        .ok_or(OFFLINE)?
        .read_exact(&mut ack)
        .await
        .map_err(|_| OFFLINE)?;
    match ack.as_slice() {
        READY => Ok(false),
        BATCH_READY if accept_batches => Ok(true),
        _ => Err(OFFLINE.into()),
    }
}

// The dedicated worker never opens the installation database or a public
// listener. The SSH stream is its lease. EOF cancels any outstanding turn.
fn ready(shell_batches: bool) -> Result<()> {
    std::io::stdout()
        .lock()
        .write_all(if shell_batches { BATCH_READY } else { READY })
        .map_err(|_| FAILED.into())
}

async fn read_frame<T: serde::de::DeserializeOwned>(
    input: &mut mpsc::Receiver<Zeroizing<Vec<u8>>>,
) -> Result<T> {
    let line = tokio::time::timeout(Duration::from_secs(3600), input.recv())
        .await
        .map_err(|_| FAILED)?
        .ok_or(FAILED)?;
    serde_json::from_slice(&line).map_err(|_| INVALID.into())
}

#[derive(serde::Deserialize)]
struct Bootstrap {
    identity: Option<goose::Wire>,
    #[serde(default)]
    files: Vec<files::Entry>,
    #[serde(default)]
    shell_batches: bool,
}

// Each worker has its own RAM directory. Numbered entries distinguish
// attachments with the same name and keep paths out of the host filesystem.
struct StagedFiles(PathBuf);

impl Drop for StagedFiles {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl StagedFiles {
    async fn receive(
        entries: &[files::Entry],
        input: &mut mpsc::Receiver<Zeroizing<Vec<u8>>>,
    ) -> Result<Option<Self>> {
        if entries.is_empty() {
            return Ok(None);
        }
        if !entries.iter().all(files::Entry::valid)
            || attachments::check(entries.iter().map(|entry| entry.size as i64))
                != attachments::Limit::Allowed
        {
            return Err(INVALID.into());
        }
        let root = PathBuf::from(format!("/dev/shm/zentrale-inputs-{}", id()?));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .map_err(|_| FAILED)?;
        let staged = Self(root);
        for (index, entry) in entries.iter().enumerate() {
            let directory = staged.0.join((index + 1).to_string());
            tokio::fs::create_dir(&directory)
                .await
                .map_err(|_| FAILED)?;
            let mut file = tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o400)
                .open(directory.join(&entry.name))
                .await
                .map_err(|_| FAILED)?;
            let mut remaining = entry.size;
            while remaining != 0 {
                let chunk = Zeroizing::new(read_frame::<String>(input).await?);
                let bytes = Zeroizing::new(Base64::decode_vec(&chunk).map_err(|_| INVALID)?);
                if bytes.len() != remaining.min(FILE_CHUNK) {
                    return Err(INVALID.into());
                }
                file.write_all(&bytes).await.map_err(|_| FAILED)?;
                remaining -= bytes.len();
            }
            file.flush().await.map_err(|_| FAILED)?;
        }
        Ok(Some(staged))
    }
}

pub async fn serve() -> Result<()> {
    if std::env::var("ZENTRALE_SANDBOX").as_deref() != Ok("microvm") {
        return Err(workspace::VM_REQUIRED.into());
    }
    // A dedicated reader lets signals cancel a worker even if the SSH peer
    // stalls halfway through a frame. No blocking reads on the runtime.
    let (send, mut input) = mpsc::channel(1);
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        loop {
            let mut line = Zeroizing::new(Vec::new());
            if stdin
                .by_ref()
                .take(LIMIT as u64)
                .read_until(b'\n', &mut line)
                .is_err()
                || line.last() != Some(&b'\n')
                || send.blocking_send(line).is_err()
            {
                break;
            }
        }
    });
    ready(false)?;
    let first: Bootstrap = read_frame(&mut input).await?;
    let files = StagedFiles::receive(&first.files, &mut input).await?;
    let signer = if let Some(identity) = first.identity {
        Some(Signer::start(identity).await?)
    } else {
        None
    };
    ready(first.shell_batches)?;
    loop {
        let Some(frame) = tokio::time::timeout(Duration::from_secs(3600), input.recv())
            .await
            .map_err(|_| FAILED)?
        else {
            return Ok(());
        };
        let Operation { name, arguments }: Operation<String> =
            serde_json::from_slice(&frame).map_err(|_| INVALID)?;
        let bytes = match name.as_str() {
            tools::shell::TOOL => {
                let shell = tools::shell::Shell::parse(&arguments).ok_or(INVALID)?;
                if matches!(shell, tools::shell::Shell::Batch { .. }) && !first.shell_batches {
                    return Err(INVALID.into());
                }
                let result = tools::shell::execute(
                    shell,
                    signer.as_ref(),
                    files.as_ref().map(|files| files.0.as_path()),
                )
                .await
                .unwrap_or_else(|error| json!({"error":error.message()}));
                let bytes = serde_json::to_vec(&result).map_err(|_| INVALID)?;
                if bytes.len() > tools::shell::FRAME_LIMIT {
                    return Err(INVALID.into());
                }
                Some(bytes)
            }
            tools::DELIVER => {
                let file = tools::delivery::WorkspaceFile::parse(&arguments).ok_or(INVALID)?;
                blocking(move || Ok(file.read())).await?
            }
            _ => return Err(INVALID.into()),
        };
        let mut stdout = std::io::stdout().lock();
        let len = bytes.as_ref().map_or(NO_FILE, |bytes| bytes.len() as u32);
        stdout
            .write_all(&len.to_be_bytes())
            .and_then(|_| stdout.write_all(bytes.as_deref().unwrap_or_default()))
            .and_then(|_| stdout.flush())
            .map_err(|_| FAILED)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn report_allows_cleanup_after_guest_deadline_and_identifies_silence() {
        let mut cmd = tokio::process::Command::new("sleep");
        cmd.arg("300");
        let mut session = Session {
            worker: Group::start(cmd, None, OFFLINE).unwrap(),
            shell_batches: true,
        };
        let request = session.report(tools::shell::TOOL, "{}", 100);
        tokio::pin!(request);
        tokio::select! {
            result = &mut request => panic!("premature timeout: {result:?}"),
            _ = tokio::time::sleep(tools::shell::TIME_LIMIT + Duration::from_secs(6)) => {}
        }
        assert!(matches!(request.await, Err(Error::Invalid(REPORT_TIMEOUT))));
    }
}
