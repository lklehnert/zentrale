//! Same agent on either end of SSH. The server owns the model conversation,
//! authorizes all calls and accepts only acknowledgements from the worker.
use super::*;
use std::io::{BufRead, Write};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use workspace::Group;

const OFFLINE: &str = "Goose konnte auf der Fernmaschine nicht ausgeführt werden. SSH und Worker-Installation prüfen.";
const LIMIT: usize = 8 * 1024 * 1024;
const READY: &[u8] = b"zentrale-goose-v1\n";

enum Location {
    Local(Agent),
    Remote(Group),
}

pub struct Session {
    location: Location,
    pending: Option<Invocation>,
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
}

#[derive(serde::Serialize)]
struct Identity<'a> {
    keys: Vec<&'a str>,
    hosts: &'a str,
    repositories: &'a [GithubRepository],
}

impl Session {
    pub async fn start(worker: Option<Remote>, tools: &Value, prompt: &str) -> Result<Self> {
        let location = if let Some(Remote {
            group: mut ssh,
            identity,
        }) = worker
        {
            // Complete the SSH handshake before sending any chat data.
            exchange(&mut ssh, None).await?;
            ssh.authenticated();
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
            tokio::time::timeout(Duration::from_secs(45), async {
                write_frame(
                    &mut ssh,
                    Start {
                        tools,
                        prompt,
                        identity,
                    },
                )
                .await?;
                ack(&mut ssh).await
            })
            .await
            .map_err(|_| OFFLINE)??;
            Location::Remote(ssh)
        } else {
            Location::Local(Agent::start(tools, prompt).await?)
        };
        Ok(Self {
            location,
            pending: None,
        })
    }

    pub async fn closed(&mut self) -> Error {
        match &mut self.location {
            Location::Local(agent) => {
                let _ = agent.child.wait().await;
                FAILED.into()
            }
            Location::Remote(ssh) => {
                // wait() closes the child's stdin. Watch the read side
                // instead. No unsolicited messages are valid here.
                if let Some(output) = ssh.0.stdout.as_mut() {
                    let _ = output.read_u8().await;
                }
                OFFLINE.into()
            }
        }
    }

    pub async fn dispatch(&mut self, name: &str, arguments: &str) -> Result<()> {
        match &mut self.location {
            Location::Local(agent) => self.pending = Some(agent.dispatch(name, arguments).await?),
            Location::Remote(ssh) => {
                exchange(ssh, Some(json!({"name":name,"arguments":arguments}))).await?
            }
        }
        Ok(())
    }

    pub async fn execute(&mut self) -> Result<Value> {
        let Location::Remote(ssh) = &mut self.location else {
            return Err(INVALID.into());
        };
        let report = async {
            write_frame(ssh, json!("execute")).await?;
            let stdout = ssh.0.stdout.as_mut().ok_or(OFFLINE)?;
            let len = stdout.read_u32().await.map_err(|_| OFFLINE)? as usize;
            if len > tools::shell::FRAME_LIMIT {
                return Err(INVALID.into());
            }
            let mut bytes = vec![0; len];
            stdout.read_exact(&mut bytes).await.map_err(|_| OFFLINE)?;
            // Read the next READY before the normal resume handshake.
            ack(ssh).await?;
            serde_json::from_slice(&bytes).map_err(|_| INVALID.into())
        };
        tokio::time::timeout(Duration::from_secs(125), report)
            .await
            .map_err(|_| OFFLINE)?
    }

    pub async fn resume(&mut self) -> Result<()> {
        match &mut self.location {
            Location::Local(agent) => agent.resume(self.pending.take().ok_or(INVALID)?).await?,
            Location::Remote(ssh) => exchange(ssh, Some(json!("resume"))).await?,
        }

        Ok(())
    }

    pub async fn finish(self, content: &str) -> Result<()> {
        match self.location {
            Location::Local(agent) => agent.finish(content).await,
            Location::Remote(mut ssh) => {
                exchange(&mut ssh, Some(json!({"finish":content}))).await?;
                ssh.0.stdin.take();
                match tokio::time::timeout(Duration::from_secs(10), ssh.0.wait()).await {
                    Ok(Ok(status)) if status.success() => Ok(()),
                    _ => Err(OFFLINE.into()),
                }
            }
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
}

pub async fn serve() -> Result<()> {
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
        if name == tools::shell::TOOL && directive == "execute" {
            let shell = tools::shell::Shell::parse(arguments).ok_or(INVALID)?;
            let result = tools::shell::execute(shell, signer.as_ref())
                .await
                .unwrap_or_else(|error| json!({"error":error.message()}));
            let bytes = serde_json::to_vec(&result).map_err(|_| INVALID)?;
            if bytes.len() > tools::shell::FRAME_LIMIT {
                return Err(INVALID.into());
            }
            {
                let mut stdout = std::io::stdout().lock();
                stdout
                    .write_all(&(bytes.len() as u32).to_be_bytes())
                    .and_then(|_| stdout.write_all(&bytes))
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
