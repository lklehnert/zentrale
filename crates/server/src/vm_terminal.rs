//! An authenticated browser socket owns the PTY and its guest lease.
use super::*;
use axum::extract::{Path, Query};
use base64ct::{Base64, Encoding};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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
    let changes = app.permissions.subscribe();
    Ok(ws
        .max_message_size(100_000)
        .max_frame_size(100_000)
        .on_upgrade(move |mut ws| async move {
            if let Err(error) = serve(&app, &headers, &id, access, changes, size, &mut ws).await {
                let _ = send(&mut ws, json!({"type":"error","message":error.message()})).await;
            }
        }))
}

async fn send(ws: &mut WebSocket, value: Value) -> Result<()> {
    ws.send(Message::Text(value.to_string().into()))
        .await
        .map_err(|_| FAILED.into())
}

async fn packet(stdin: &mut tokio::process::ChildStdin, frame: &Value) -> Result<()> {
    let mut line = frame.to_string();
    line.push('\n');
    tokio::time::timeout(Duration::from_secs(8), stdin.write_all(line.as_bytes()))
        .await
        .map_err(|_| FAILED)?
        .map_err(|_| FAILED.into())
}

async fn serve(
    app: &App,
    headers: &HeaderMap,
    id: &str,
    access: workspace::Grant,
    mut changes: watch::Receiver<()>,
    size: Size,
    ws: &mut WebSocket,
) -> Result<()> {
    if grant(app, headers, id)? != access {
        return Err(Error::Session);
    }
    let mut worker = access.terminal(app).await?;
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
                frame = ws.recv() => {
                    match browser_frame(ws, frame).await? {
                        Input::Control => (),
                        Input::Closed => return Ok(()),
                        Input::Frame(input) if input["type"] == "resize" => packet(&mut stdin, &input).await?,
                        Input::Frame(_) => return Err(FAILED.into()),
                    }
                }
                result = changes.changed() => {
                    if result.is_err() || grant(app, headers, id)? != access {
                        return Err(Error::Session);
                    }
                }
            }
        }
    }
    worker.authenticated();
    send(ws, json!({"type":"status","status":"ready"})).await?;
    let mut output = vec![0; 16 * 1024];
    let mut sequence = 0;
    let mut recheck = tokio::time::interval(Duration::from_secs(30));
    loop {
        tokio::select! {
            result = stdout.read(&mut output) => {
                let count = result.map_err(|_| FAILED)?;
                if count == 0 {
                    drop(stdin);
                    let status = worker.0.wait().await.map_err(|_| FAILED)?;
                    return send(ws,json!({"type":"exit","code":status.code()})).await;
                }
                ws.send(Message::Binary(output[..count].to_vec().into())).await.map_err(|_| FAILED)?;
            }
            frame = ws.recv() => {
                if let Input::Frame(input) = match browser_frame(ws, frame).await? {
                    Input::Closed => return Ok(()),
                    other => other,
                } {
                    seq(&input, &mut sequence)?;
                    packet(&mut stdin, &input).await?;
                    send(ws,json!({"type":"ack","sequence":sequence})).await?;
                }
            }
            _ = recheck.tick() => {
                if grant(app, headers, id)? != access { return Err(Error::Session); }
            }
            changed = changes.changed() => {
                if changed.is_err() || grant(app, headers, id)? != access { return Err(Error::Session); }
            }
        }
    }
}

fn seq(frame: &Value, value: &mut u64) -> Result<()> {
    let next = value.checked_add(1).ok_or(FAILED)?;
    if frame["sequence"].as_u64() != Some(next) {
        return Err(FAILED.into());
    }
    *value = next;
    Ok(())
}

enum Input {
    Closed,
    Control,
    Frame(Value),
}

async fn browser_frame(
    ws: &mut WebSocket,
    event: Option<std::result::Result<Message, axum::Error>>,
) -> Result<Input> {
    let Some(Ok(event)) = event else {
        return Ok(Input::Closed);
    };
    let raw = match event {
        Message::Close(_) => return Ok(Input::Closed),
        Message::Ping(_) | Message::Pong(_) => return Ok(Input::Control),
        Message::Text(raw) => raw,
        _ => return Err(FAILED.into()),
    };
    let v: Value = serde_json::from_str(&raw).map_err(|_| FAILED)?;
    match text(&v, "type") {
        "close" => Ok(Input::Closed),
        "ping" => {
            send(ws, json!({"type":"pong"})).await?;
            Ok(Input::Control)
        }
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
