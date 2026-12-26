//! Single-use vendor SDK process. Only authenticated RedPill text can be
//! previewed. No final result is usable before EOF and a successful exit.
use super::inference::Request;
use crate::{Network, routes::Routes, sdk, text};
use serde_json::Value;
use std::io::{Error, Result};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

fn invalid() -> Error {
    Error::other("verified inference failed")
}

pub(super) async fn run(
    routes: &Routes,
    request: &Request<'_>,
    mut preview: impl FnMut(&str) -> crate::Result<()>,
) -> Result<Value> {
    let kind = request.endpoint.kind();
    let key = request.key.unwrap_or(&request.endpoint.key);
    if request.private && request.network == Network::Direct
        || key.is_empty()
        || !request.endpoint.encrypted()
    {
        return Err(invalid());
    }
    let mut worker = sdk::start(kind, key, request.body, routes, request.network).await?;
    let child = &mut worker.child;

    const LIMIT: u64 = 32 * 1024 * 1024;
    let mut out = BufReader::new(child.stdout.take().ok_or_else(invalid)?.take(LIMIT + 1));
    let mut visible = String::new();
    let mut tick = None;
    let mut frame = Vec::new();
    loop {
        frame.clear();
        let size = out.read_until(b'\n', &mut frame).await?;
        if size == 0 || size > 16 * 1024 * 1024 || out.get_ref().limit() == 0 {
            return Err(invalid());
        }
        let mut data: Value = serde_json::from_slice(&frame).map_err(|_| invalid())?;
        if !frame.ends_with(b"\n") {
            if !child.wait().await?.success() || data["status"] != 200 {
                return Err(invalid());
            }
            let result = data["result"].take();
            let [choice] = result["choices"].as_array().ok_or_else(invalid)?.as_slice() else {
                return Err(invalid());
            };
            let message = &choice["message"];
            if message["role"] != "assistant"
                || !matches!(
                    text(choice, "finish_reason"),
                    "stop" | "length" | "tool_calls" | "content_filter"
                )
                || (!visible.is_empty() && message["content"] != visible)
            {
                return Err(invalid());
            }
            return Ok(result);
        }
        let part = data["preview"].as_str().ok_or_else(invalid)?;
        if kind != "redpill"
            || data.as_object().is_none_or(|o| o.len() != 1)
            || part.is_empty()
            || visible.len() + part.len() > 1_000_000
        {
            return Err(invalid());
        }
        visible.push_str(part);
        let now = tokio::time::Instant::now();
        if tick.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(60)) {
            preview(&visible).map_err(|_| invalid())?;
            tick = Some(now);
        }
    }
}
