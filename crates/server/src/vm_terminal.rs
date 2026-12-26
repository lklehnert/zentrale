//! A PTY is leased by its browser connection. Private terminals use the
//! existing private chat socket and leave the workspace in that session's RAM.
use super::*;
use axum::extract::{Path, Query};
use base64ct::{Base64, Encoding};
use std::pin::Pin;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
};

const FAILED: &str = "Das VM-Terminal konnte nicht verbunden werden.";
const READY: &[u8] = b"\x00ZENTRALE_TERMINAL_READY\n";

#[derive(Deserialize)]
pub struct Size {
    cols: Option<u16>,
    rows: Option<u16>,
}

impl Size {
    fn value(&self) -> Value {
        json!({"cols":self.cols.unwrap_or(120).clamp(2,500),
            "rows":self.rows.unwrap_or(32).clamp(2,300)})
    }
}

fn grant(app: &App, headers: &HeaderMap, id: &str) -> Result<workspace::Grant> {
    let store = app.store()?;
    let user = app.require(&store.db, headers)?;
    let agent = chat::editable(&store.db, text(&user, "id"), id)?;
    workspace::Grant::resolve(&store.db, &agent)?
        .filter(workspace::Grant::guest)
        .ok_or("Bitte unter /machine zuerst eine MicroVM-Fernmaschine auswählen.".into())
}

pub async fn diagnose(
    State(app): State<App>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    if !app.same_origin(&headers) {
        return Ok(Status::FORBIDDEN.into_response());
    }
    grant(&app, &headers, &id)?;
    Ok(Json(json!({"status":"ok"})).into_response())
}

pub async fn connect(
    State(app): State<App>,
    Path(id): Path<String>,
    Query(size): Query<Size>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    if !app.same_origin(&headers) {
        return Ok(Status::FORBIDDEN.into_response());
    }
    let access = grant(&app, &headers, &id)?;
    let mut changes = app.permissions.subscribe();
    Ok(ws
        .max_message_size(100_000)
        .max_frame_size(100_000)
        .on_upgrade(move |mut ws| async move {
            let supervise = async {
                let mut check = tokio::time::interval(Duration::from_secs(30));
                loop {
                    tokio::select! {
                        _ = check.tick() => (),
                        result = changes.changed() => result.map_err(|_| Error::Session)?,
                    }
                    if grant(&app, &headers, &id)? != access {
                        return Err(Error::Session);
                    }
                }
            };
            let run = async {
                if grant(&app, &headers, &id)? != access {
                    return Err(Error::Session);
                }
                relay(Wire::Browser(&mut ws), access.terminal(&app).await?, size).await
            };
            let result = tokio::select! { result = run => result, result = supervise => result };
            if let Err(error) = result {
                let _ = Wire::Browser(&mut ws).send(problem(error)).await;
            }
        }))
}

fn problem(error: Error) -> Value {
    json!({"type":"error","message":error.message()})
}

pub(crate) struct Private {
    pub id: String,
    input: mpsc::Sender<Value>,
    output: mpsc::Receiver<Value>,
    runner: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
}

impl Private {
    pub fn open(
        id: &str,
        data: &Value,
        app: App,
        network: Network,
        machine: Arc<workspace::PrivateWorkspace>,
    ) -> Result<Self> {
        let size = serde_json::from_value(data.clone()).map_err(|_| FAILED)?;
        let (input, mut commands) = mpsc::channel(16);
        let (events, output) = mpsc::channel(8);
        let runner = Box::pin(async move {
            let result = async {
                let mut wire = Wire::Private(&mut commands, &events);
                wire.send(json!({"type":"status","status":"starting"}))
                    .await?;
                relay(wire, machine.terminal(&app, network).await?, size).await
            }
            .await;
            if let Err(error) = result {
                let _ = events.send(problem(error)).await;
            }
        });
        Ok(Self {
            id: id.into(),
            input,
            output,
            runner: Some(runner),
        })
    }

    pub fn input(&self, frame: Value) -> Result<()> {
        self.input.try_send(frame).map_err(|_| FAILED.into())
    }

    pub async fn next(&mut self) -> Option<Value> {
        if let Some(run) = &mut self.runner {
            tokio::select! {
                value = self.output.recv() => return value,
                () = run => self.runner = None,
            }
        }
        self.output.recv().await
    }
}

enum Wire<'a> {
    Browser(&'a mut WebSocket),
    Private(&'a mut mpsc::Receiver<Value>, &'a mpsc::Sender<Value>),
}

impl Wire<'_> {
    async fn send(&mut self, value: Value) -> Result<()> {
        match self {
            Self::Browser(ws) => ws
                .send(Message::Text(value.to_string().into()))
                .await
                .map_err(|_| FAILED.into()),
            Self::Private(_, frames) => frames.send(value).await.map_err(|_| FAILED.into()),
        }
    }

    async fn write(&mut self, bytes: &[u8]) -> Result<()> {
        match self {
            Self::Browser(ws) => ws
                .send(Message::Binary(bytes.to_vec().into()))
                .await
                .map_err(|_| FAILED.into()),
            Self::Private(_, _) => {
                self.send(json!({"type":"output","data":Base64::encode_string(bytes)}))
                    .await
            }
        }
    }

    async fn pong(&mut self) -> Result<()> {
        self.send(json!({"type":"pong"})).await
    }

    async fn input(&mut self) -> Result<Input> {
        let frame = match self {
            Self::Private(input, _) => input.recv().await,
            Self::Browser(ws) => match ws.recv().await {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => return Ok(Input::Control),
                Some(Ok(Message::Text(raw))) => {
                    Some(serde_json::from_str(&raw).map_err(|_| FAILED)?)
                }
                Some(Ok(Message::Binary(_))) => return Err(FAILED.into()),
                _ => None,
            },
        };
        let Some(v) = frame else {
            return Ok(Input::Closed);
        };
        match text(&v, "type") {
            "close" => Ok(Input::Closed),
            "ping" => Ok(Input::Ping),
            "input" if v["encoding"] == "base64" && text(&v, "data").len() <= 87_384 => {
                let decoded = Base64::decode_vec(text(&v, "data")).map_err(|_| FAILED)?;
                if decoded.len() > 65_536 {
                    return Err(FAILED.into());
                }
                Ok(Input::Frame(v))
            }
            "resize"
                if v["cols"].as_u64().is_some_and(|n| (2..=500).contains(&n))
                    && v["rows"].as_u64().is_some_and(|n| (2..=300).contains(&n)) =>
            {
                Ok(Input::Frame(v))
            }
            _ => Err(FAILED.into()),
        }
    }
}

async fn packet(stdin: &mut tokio::process::ChildStdin, frame: &Value) -> Result<()> {
    let mut line = frame.to_string();
    line.push('\n');
    tokio::time::timeout(Duration::from_secs(8), stdin.write_all(line.as_bytes()))
        .await
        .map_err(|_| FAILED)?
        .map_err(|_| FAILED.into())
}

async fn relay(mut wire: Wire<'_>, mut worker: workspace::Group, size: Size) -> Result<()> {
    let mut stdin = worker.0.stdin.take().ok_or(FAILED)?;
    let mut stdout = worker.0.stdout.take().ok_or(FAILED)?;
    packet(&mut stdin, &size.value()).await?;
    {
        let start = tokio::time::timeout(workspace::VM_START, async {
            let mut proof = [0; READY.len()];
            stdout.read_exact(&mut proof).await.map_err(|_| FAILED)?;
            if proof != READY {
                return Err(FAILED.into());
            }
            Ok::<_, Error>(())
        });
        tokio::pin!(start);
        loop {
            tokio::select! {
                result = &mut start => { result.map_err(|_| FAILED)??; break; }
                frame = wire.input() => match frame? {
                    Input::Control => (),
                    Input::Ping => wire.pong().await?,
                    Input::Closed => return Ok(()),
                    Input::Frame(input) if input["type"] == "resize" => packet(&mut stdin, &input).await?,
                    Input::Frame(_) => return Err(FAILED.into()),
                },
            }
        }
    }
    worker.authenticated();
    wire.send(json!({"type":"status","status":"ready"})).await?;
    let mut output = vec![0; 16 * 1024];
    let mut sequence = 0u64;
    loop {
        tokio::select! {
            result = stdout.read(&mut output) => {
                let count = result.map_err(|_| FAILED)?;
                if count == 0 {
                    drop(stdin);
                    let status = worker.0.wait().await.map_err(|_| FAILED)?;
                    return wire.send(json!({"type":"exit","code":status.code()})).await;
                }
                wire.write(&output[..count]).await?;
            }
            frame = wire.input() => match frame? {
                Input::Control => (),
                Input::Ping => wire.pong().await?,
                Input::Closed => return Ok(()),
                Input::Frame(input) => {
                    sequence = sequence.checked_add(1).ok_or(FAILED)?;
                    if input["sequence"].as_u64() != Some(sequence) {
                        return Err(FAILED.into());
                    }
                    packet(&mut stdin, &input).await?;
                    wire.send(json!({"type":"ack","sequence":sequence})).await?;
                }
            },
        }
    }
}

enum Input {
    Closed,
    Control,
    Ping,
    Frame(Value),
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::process::Command;

    #[tokio::test]
    async fn private_wire_uses_the_same_pty_receipts_and_encodes_output() {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            r#"read -r size
printf '\000ZENTRALE_TERMINAL_READY\n'
read -r input
printf '%s\n' "$input"
exit 7"#,
        ]);
        let worker = workspace::Group::start(command, None, FAILED).unwrap();
        let (input, mut commands) = mpsc::channel(16);
        let (events, mut output) = mpsc::channel(8);
        let run = relay(
            Wire::Private(&mut commands, &events),
            worker,
            Size {
                cols: None,
                rows: None,
            },
        );
        let browser = async {
            assert_eq!(output.recv().await.unwrap()["status"], "ready");
            let frame = json!({"type":"input","encoding":"base64","data":"eAo=","sequence":1});
            input.send(frame.clone()).await.unwrap();
            let mut answer = Vec::new();
            let mut ack = false;
            loop {
                let item = output.recv().await.unwrap();
                match text(&item, "type") {
                    "ack" => ack = item["sequence"] == 1,
                    "output" => answer.extend(Base64::decode_vec(text(&item, "data")).unwrap()),
                    "exit" => {
                        assert_eq!(item["code"], 7);
                        break;
                    }
                    _ => panic!("unexpected terminal frame"),
                }
            }
            assert!(ack);
            assert_eq!(String::from_utf8(answer).unwrap().trim(), frame.to_string());
        };
        let (result, ()) =
            tokio::time::timeout(Duration::from_secs(3), async { tokio::join!(run, browser) })
                .await
                .unwrap();
        assert!(result.is_ok());
    }
}
