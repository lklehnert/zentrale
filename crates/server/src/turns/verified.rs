//! Single-use vendor SDK process. Only authenticated response text can be
//! previewed. No final result is usable before EOF and a successful exit.
use super::{
    Update,
    inference::{Failure, RESPONSE_IDLE_LIMIT, Request, verified_stream},
};
use crate::{Network, routes::Routes, sdk, text};
use serde_json::Value;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use zentrale_engine::stream::Thinking;

fn failure(data: &Value) -> Failure {
    match (data["status"].as_u64(), data["failure"].as_str()) {
        (Some(status @ 400..=599), _) => Failure::Http(status as u16),
        (_, Some("gateway-proof")) => Failure::GatewayProof,
        (_, Some("serving-proof")) => Failure::ServingProof,
        (_, Some("evidence-unavailable")) => Failure::EvidenceUnavailable,
        (_, Some("stream")) => Failure::Invalid,
        _ => Failure::Connection,
    }
}

pub(super) async fn run(
    kind: &str,
    routes: &Routes,
    request: &Request<'_>,
    progress: impl FnMut(Phase),
    notify: impl FnMut(Update<'_>) -> crate::Result<()>,
) -> Result<Value, Failure> {
    let key = request.key.unwrap_or(&request.endpoint.key);
    if request.private && request.network == Network::Direct || key.is_empty() {
        return Err(Failure::Connection);
    }
    let collateral = (kind == "nearai").then_some(sdk::Collateral {
        path: request.collateral,
        read_only: request.private,
    });
    let mut worker =
        sdk::start(kind, key, request.body, routes, request.network, collateral).await?;
    let child = &mut worker.child;
    let output = child.stdout.take().ok_or(Failure::Connection)?;
    let result = read(kind, output, progress, notify, RESPONSE_IDLE_LIMIT).await?;
    if !child.wait().await?.success() {
        return Err(Failure::Connection);
    }
    Ok(result)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Phase {
    Setup,
    Request,
    Stream,
    Verification,
}

impl Phase {
    pub(super) fn timeout_message(self) -> &'static str {
        match self {
            Self::Setup => {
                "Die sichere Modellverbindung konnte nicht rechtzeitig aufgebaut werden."
            }
            Self::Request => "Das Modell hat nicht rechtzeitig mit der Antwort begonnen.",
            Self::Stream => "Der Modellstream hat zu lange keine Daten geliefert.",
            Self::Verification => "Die Abschlussprüfung der Modellantwort hat zu lange gedauert.",
        }
    }
}

async fn read(
    kind: &str,
    output: impl tokio::io::AsyncRead + Unpin,
    mut on_progress: impl FnMut(Phase),
    mut notify: impl FnMut(Update<'_>) -> crate::Result<()>,
    idle: Duration,
) -> Result<Value, Failure> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    let mut out = BufReader::new(output.take(LIMIT + 1));
    let mut visible = String::new();
    let mut thinking = Thinking::default();
    let mut tick = None;
    let mut thinking_tick = None;
    let mut frame = Vec::new();
    let mut phase = verified_stream(kind).then_some(Phase::Setup);
    loop {
        frame.clear();
        let size = tokio::time::timeout(idle, out.read_until(b'\n', &mut frame))
            .await
            .map_err(|_| phase.map_or(Failure::TimedOut, Failure::SdkIdle))??;
        if size == 0 || size > 16 * 1024 * 1024 || out.get_ref().limit() == 0 {
            return Err(Failure::Invalid);
        }
        let mut data: Value = serde_json::from_slice(&frame).map_err(|_| Failure::Invalid)?;
        if !frame.ends_with(b"\n") {
            if data["status"] != 200 {
                return Err(failure(&data));
            }
            let result = data["result"].take();
            let [choice] = result["choices"]
                .as_array()
                .ok_or(Failure::Invalid)?
                .as_slice()
            else {
                return Err(Failure::Invalid);
            };
            let message = &choice["message"];
            if message["role"] != "assistant"
                || !matches!(
                    text(choice, "finish_reason"),
                    "stop" | "length" | "tool_calls" | "content_filter"
                )
                || (!visible.is_empty() && message["content"] != visible)
            {
                return Err(Failure::Invalid);
            }
            return Ok(result);
        }
        if !verified_stream(kind) || data.as_object().is_none_or(|o| o.len() != 1) {
            return Err(Failure::Invalid);
        }
        if let Some(progress) = data.get_mut("progress") {
            let stage = serde_json::from_value(progress.take()).map_err(|_| Failure::Invalid)?;
            on_progress(stage);
            phase = Some(stage);
            continue;
        }
        phase = Some(Phase::Stream);
        let now = tokio::time::Instant::now();
        if let Some(part) = data["thinking"].as_str().filter(|s| !s.is_empty()) {
            if visible.is_empty() {
                thinking.push(part);
                if thinking_tick.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(60))
                {
                    notify(Update::Thinking(thinking.snapshot().1))
                        .map_err(|_| Failure::Connection)?;
                    thinking_tick = Some(now);
                }
            }
            continue;
        }
        let part = data["preview"].as_str().ok_or(Failure::Invalid)?;
        if part.is_empty() || visible.len() + part.len() > 1_000_000 {
            return Err(Failure::Invalid);
        }
        visible.push_str(part);
        if tick.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(60)) {
            notify(Update::Preview(&visible)).map_err(|_| Failure::Connection)?;
            tick = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn near_rejection_preserves_payload_too_large_status() {
        let result = read(
            "nearai",
            &br#"{"status":413}"#[..],
            |_| {},
            |_| panic!(),
            Duration::from_secs(1),
        )
        .await;
        assert!(matches!(result, Err(Failure::Http(413))));
    }

    #[test]
    fn progress_frames_report_the_actual_phase_without_displaying_text() {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                for (frames, phase) in [
                    ("", Phase::Setup),
                    ("{\"progress\":\"request\"}\n", Phase::Request),
                    ("{\"progress\":\"stream\"}\n", Phase::Stream),
                    ("{\"progress\":\"verification\"}\n", Phase::Verification),
                ] {
                    let (mut pipe, reader) = tokio::io::duplex(128);
                    pipe.write_all(frames.as_bytes()).await.unwrap();
                    let result = read(
                        "redpill",
                        reader,
                        |_| {},
                        |_| panic!(),
                        Duration::from_millis(5),
                    )
                    .await;
                    assert!(matches!(result, Err(Failure::SdkIdle(actual)) if actual == phase));
                }
            });
    }
}
