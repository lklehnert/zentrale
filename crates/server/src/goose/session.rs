//! One guest worker connection. The server owns the model conversation,
//! authorizes calls and accepts only acknowledgements from the worker.
use super::*;
use base64ct::{Base64, Encoding};
use std::io::{BufRead, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use workspace::Group;
use zentrale_engine::attachments;

const OFFLINE: &str = "Goose konnte auf der Fernmaschine nicht ausgeführt werden. SSH und Worker-Installation prüfen.";
const LIMIT: usize = 8 * 1024 * 1024;
const FILE_CHUNK: usize = 256 * 1024;
const NO_FILE: u32 = u32::MAX;
const READY: &[u8] = b"zentrale-goose-v1\n";

pub struct Session {
    worker: Group,
}

pub struct Remote {
    pub group: Group,
    pub identity: Option<GuestIdentity>,
}

#[derive(serde::Serialize)]
struct Start<'a> {
    tools: &'a Value,
    prompt: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    identity: Option<Identity<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    files: Vec<&'a files::Entry>,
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
        tools: &Value,
        prompt: &str,
        inputs: &files::Inputs,
    ) -> Result<Self> {
        exchange(&mut worker, None).await?;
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
        let timeout = Duration::from_secs(if files.is_empty() { 45 } else { 180 });
        tokio::time::timeout(timeout, async {
            write_frame(
                &mut worker,
                Start {
                    tools,
                    prompt,
                    identity,
                    files,
                },
            )
            .await?;
            for (_, file) in inputs.iter() {
                for bytes in file.bytes().chunks(FILE_CHUNK) {
                    let chunk = Zeroizing::new(Base64::encode_string(bytes));
                    write_frame(&mut worker, chunk.as_str()).await?;
                }
            }
            ack(&mut worker).await
        })
        .await
        .map_err(|_| OFFLINE)??;
        Ok(Self { worker })
    }

    pub async fn closed(&mut self) {
        // wait() closes the child's stdin. Watch the read side instead.
        if let Some(output) = self.worker.0.stdout.as_mut() {
            let _ = output.read_u8().await;
        }
    }

    pub async fn dispatch(&mut self, name: &str, arguments: &str) -> Result<()> {
        exchange(
            &mut self.worker,
            Some(json!({"name":name,"arguments":arguments})),
        )
        .await
    }

    pub async fn execute(&mut self) -> Result<Value> {
        let bytes = self
            .report(tools::shell::FRAME_LIMIT)
            .await?
            .ok_or(INVALID)?;
        serde_json::from_slice(&bytes).map_err(|_| INVALID.into())
    }

    pub async fn file(&mut self) -> Result<Option<Vec<u8>>> {
        self.report(tools::delivery::LIMIT).await
    }

    async fn report(&mut self, limit: usize) -> Result<Option<Vec<u8>>> {
        let ssh = &mut self.worker;
        let report = async {
            write_frame(ssh, json!("execute")).await?;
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
            // Read the next READY before the normal resume handshake.
            ack(ssh).await?;
            Ok(bytes)
        };
        tokio::time::timeout(Duration::from_secs(125), report)
            .await
            .map_err(|_| OFFLINE)?
    }

    pub async fn resume(&mut self) -> Result<()> {
        exchange(&mut self.worker, Some(json!("resume"))).await
    }

    pub async fn finish(mut self, content: &str) -> Result<()> {
        exchange(&mut self.worker, Some(json!({"finish":content}))).await?;
        self.worker.0.stdin.take();
        match tokio::time::timeout(Duration::from_secs(10), self.worker.0.wait()).await {
            Ok(Ok(status)) if status.success() => Ok(()),
            _ => Err(OFFLINE.into()),
        }
    }
}

async fn exchange(ssh: &mut Group, frame: Option<Value>) -> Result<()> {
    let timeout = if frame.is_none() {
        workspace::VM_START
    } else {
        Duration::from_secs(45)
    };
    tokio::time::timeout(timeout, async {
        if let Some(frame) = frame {
            write_frame(ssh, frame).await?;
        }
        ack(ssh).await
    })
    .await
    .map_err(|_| OFFLINE)?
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

async fn ack(ssh: &mut Group) -> Result<()> {
    let mut ack = [0; READY.len()];
    ssh.0
        .stdout
        .as_mut()
        .ok_or(OFFLINE)?
        .read_exact(&mut ack)
        .await
        .map_err(|_| OFFLINE)?;
    if ack != READY {
        return Err(OFFLINE.into());
    }
    Ok(())
}

// The dedicated worker never opens the installation database or a public
// listener. The SSH stream is its lease. EOF cancels any outstanding turn.
fn ready() -> Result<()> {
    std::io::stdout()
        .lock()
        .write_all(READY)
        .map_err(|_| FAILED.into())
}

async fn receive<T: serde::de::DeserializeOwned>(
    input: &mut mpsc::Receiver<Zeroizing<Vec<u8>>>,
) -> Result<T> {
    ready()?;
    read_frame(input).await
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
    tools: Value,
    prompt: String,
    identity: Option<guest_ssh::Wire>,
    #[serde(default)]
    files: Vec<files::Entry>,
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
    let first: Bootstrap = receive(&mut input).await?;
    let files = StagedFiles::receive(&first.files, &mut input).await?;
    let signer = if let Some(identity) = first.identity {
        Some(Signer::start(identity).await?)
    } else {
        None
    };
    let mut agent = Agent::start(&first.tools, &first.prompt).await?;
    for index in 0..=zentrale_worker::goose::TOOL_LIMIT {
        let frame: Value = tokio::select! {
            _ = agent.child.wait() => return Err(FAILED.into()),
            frame = receive(&mut input) => frame?,
        };
        if let Some(content) = frame["finish"].as_str() {
            agent.finish(content).await?;
            return ready();
        }
        if index == zentrale_worker::goose::TOOL_LIMIT {
            break;
        }
        let name = frame["name"].as_str().ok_or(INVALID)?;
        let arguments = frame["arguments"].as_str().ok_or(INVALID)?;
        let invocation = agent.dispatch(name, arguments).await?;
        let mut directive: Value = receive(&mut input).await?;
        if directive == "execute" {
            let bytes = match name {
                tools::shell::TOOL => {
                    let shell = tools::shell::Shell::parse(arguments).ok_or(INVALID)?;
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
                    let file = tools::delivery::WorkspaceFile::parse(arguments).ok_or(INVALID)?;
                    blocking(move || Ok(file.read())).await?
                }
                _ => return Err(INVALID.into()),
            };
            {
                let mut stdout = std::io::stdout().lock();
                let len = bytes.as_ref().map_or(NO_FILE, |bytes| bytes.len() as u32);
                stdout
                    .write_all(&len.to_be_bytes())
                    .and_then(|_| stdout.write_all(bytes.as_deref().unwrap_or_default()))
                    .and_then(|_| stdout.flush())
                    .map_err(|_| FAILED)?;
            }
            directive = receive(&mut input).await?;
        }
        if directive != "resume" {
            return Err(INVALID.into());
        }
        agent.resume(invocation).await?;
    }
    Err(INVALID.into())
}
