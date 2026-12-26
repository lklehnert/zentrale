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

impl Session {
    pub async fn start(worker: Option<Group>, body: &Value) -> Result<Self> {
        let prompt = body["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .find(|m| m["role"] == "user")
            .and_then(|m| m["content"].as_str())
            .unwrap_or("");
        let tools = &body["tools"];
        let location = if let Some(mut ssh) = worker {
            // Complete the SSH handshake before sending any chat data.
            exchange(&mut ssh, None).await?;
            ssh.authenticated();
            exchange(&mut ssh, Some(json!({"tools":tools,"prompt":prompt}))).await?;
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

    pub async fn dispatch(&mut self, f: &Function) -> Result<()> {
        match &mut self.location {
            Location::Local(agent) => self.pending = Some(agent.dispatch(f).await?),
            Location::Remote(ssh) => {
                exchange(ssh, Some(json!({"name":f.name,"arguments":f.arguments}))).await?
            }
        }
        Ok(())
    }

    pub async fn resume(&mut self, output: Value, f: Function, body: &mut Value) -> Result<()> {
        match &mut self.location {
            Location::Local(agent) => agent.resume(self.pending.take().ok_or(INVALID)?).await?,
            Location::Remote(ssh) => exchange(ssh, Some(json!("resume"))).await?,
        }
        let messages = body["messages"].as_array_mut().ok_or(Error::Internal)?;
        messages.push(
            json!({"role":"assistant","content":null,"tool_calls":[{"id":f.id,"type":"function",
            "function":{"name":f.name,"arguments":f.arguments}}]}),
        );
        messages.push(json!({"role":"tool","tool_call_id":f.id,"content":output.to_string()}));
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
    let transfer = async {
        if let Some(frame) = frame {
            let mut line = frame.to_string();
            line.push('\n');
            if line.len() > LIMIT {
                return Err(INVALID);
            }
            ssh.0
                .stdin
                .as_mut()
                .ok_or(OFFLINE)?
                .write_all(line.as_bytes())
                .await
                .map_err(|_| OFFLINE)?;
        }
        let mut ack = [0; READY.len()];
        ssh.0
            .stdout
            .as_mut()
            .ok_or(OFFLINE)?
            .read_exact(&mut ack)
            .await
            .map_err(|_| OFFLINE)?;
        if ack != READY {
            return Err(OFFLINE);
        }
        Ok(())
    };
    tokio::time::timeout(timeout, transfer)
        .await
        .map_err(|_| OFFLINE)??;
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

async fn receive(input: &mut mpsc::Receiver<Vec<u8>>) -> Result<Value> {
    ready()?;
    let line = tokio::time::timeout(Duration::from_secs(3600), input.recv())
        .await
        .map_err(|_| FAILED)?
        .ok_or(FAILED)?;
    serde_json::from_slice(&line).map_err(|_| INVALID.into())
}

pub async fn serve() -> Result<()> {
    // A dedicated reader lets signals cancel a worker even if the SSH peer
    // stalls halfway through a frame. No blocking reads on the runtime.
    let (send, mut input) = mpsc::channel(1);
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        loop {
            let mut line = Vec::new();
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
    let first = receive(&mut input).await?;
    let mut agent = Agent::start(&first["tools"], first["prompt"].as_str().ok_or(INVALID)?).await?;
    for index in 0..=zentrale_worker::goose::TOOL_LIMIT {
        let frame = tokio::select! {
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
        let function = Function {
            name: frame["name"].as_str().ok_or(INVALID)?.into(),
            arguments: frame["arguments"].as_str().ok_or(INVALID)?.into(),
            ..Default::default()
        };
        let invocation = agent.dispatch(&function).await?;
        if receive(&mut input).await? != "resume" {
            return Err(INVALID.into());
        }
        agent.resume(invocation).await?;
    }
    Err(INVALID.into())
}
