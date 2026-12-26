//! One model call. The caller owns retry, tool validation and accounting.
use super::{Result, routes, verified};
use crate::{Network, endpoint, tor};
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use zentrale_engine::{
    inference::Protocol,
    stream::{Function, Stream},
};
use zeroize::Zeroizing;

pub(super) struct Request<'a> {
    pub endpoint: &'a endpoint::Endpoint,
    pub body: &'a Value,
    pub key: Option<&'a str>,
    pub network: Network,
    pub private: bool,
}

pub(super) struct Reply {
    pub result: Value,
    pub function: Option<Function>,
}

pub(super) fn body(
    endpoint: &endpoint::Endpoint,
    model: &str,
    level: &str,
    history: Vec<Value>,
) -> Value {
    let mut body = json!({"model":model,"stream":true,"messages":history,
            "stream_options":{"include_usage":true}});
    if endpoint
        .verified(model)
        .is_some_and(|kind| !matches!(kind, "redpill" | "tinfoil"))
    {
        body["stream"] = false.into();
        body.as_object_mut().unwrap().remove("stream_options");
    }
    if !matches!(level, "" | "default") {
        body["reasoning_effort"] = level.into();
    }
    body
}

// Keep secrets out of argv and the environment. The body goes over stdin,
// avoiding curl's config line length limit for large files. In silent mode
// fd 2 can carry a separate, read-only anonymous pipe for the auth header.
pub(super) async fn call(
    routes: &routes::Routes,
    request: Request<'_>,
    mut preview: impl FnMut(&str) -> Result<()>,
) -> std::io::Result<Reply> {
    use std::io::Error;
    let bad = || Error::other("incomplete model response");
    let body = request.body;
    if let Some(kind) = request.endpoint.verified(crate::text(body, "model")) {
        let mut result = tokio::time::timeout(
            Duration::from_secs(300),
            verified::run(kind, routes, &request, preview),
        )
        .await
        .map_err(|_| bad())??;
        let function = Stream::completed_function(&mut result["choices"][0]);
        return Ok(Reply { result, function });
    }
    let mut vendor_body;
    let body = if request.endpoint.kind() == "venice" {
        vendor_body = body.clone();
        vendor_body["venice_parameters"] =
            json!({"include_venice_system_prompt":false,"enable_web_search":"off"});
        &vendor_body
    } else {
        body
    };
    let mut cmd = request.endpoint.request(request.key)?;
    if request.private && request.network == Network::Direct
        || request.network == Network::Tor && !tor::Tor::supports(request.endpoint)
    {
        return Err(bad());
    }
    let _tunnel = routes.bind(request.network, &mut cmd).await?;
    let mut child = cmd
        .args([
            "--no-buffer",
            "--max-time",
            "300",
            "--header",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
            "--url",
            &request.endpoint.url,
        ])
        .stdin(Stdio::piped())
        .spawn()?;
    let bytes = Zeroizing::new(serde_json::to_vec(body).map_err(Error::other)?);
    child.stdin.take().unwrap().write_all(&bytes).await?;
    drop(bytes);
    let mut lines = BufReader::new(child.stdout.take().unwrap().take(16 * 1024 * 1024 + 1)).lines();
    let mut bytes = 0;
    let mut stream = Stream::default();
    let mut last = 0;
    let mut tick = tokio::time::Instant::now();
    loop {
        let line = lines.next_line().await?;
        bytes += line.as_ref().map_or(0, |s| s.len() + 1);
        if bytes > 16 * 1024 * 1024 {
            return Err(bad());
        }
        let event = stream.line(Protocol::Chat, line.as_deref());
        let visible = stream.visible_text();
        if visible.len() > 1_000_000 {
            return Err(bad());
        }
        if visible.len() > last && (last == 0 || tick.elapsed() >= Duration::from_millis(60)) {
            preview(visible).map_err(|_| bad())?;
            last = visible.len();
            tick = tokio::time::Instant::now();
        }
        if let Some(event) = event {
            if line.is_none() && !child.wait().await?.success() {
                return Err(bad());
            }
            return Ok(Reply {
                result: event["result"].clone(),
                function: stream.take_function(),
            });
        }
        if line.is_none() {
            return Err(bad());
        }
    }
}
