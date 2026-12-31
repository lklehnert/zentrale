//! One model call. The caller owns retry, tool validation and accounting.
use super::{Result, Update, routes, verified};
use crate::{Network, endpoint, tor};
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use zentrale_engine::{
    inference::Protocol,
    stream::{Function, FunctionError, Stream},
};
use zeroize::Zeroizing;

mod responses;

pub(super) const RESPONSE_IDLE_LIMIT: Duration = Duration::from_secs(90);

pub(super) fn verified_stream(kind: &str) -> bool {
    matches!(kind, "redpill" | "tinfoil" | "nearai")
}

pub(super) struct Request<'a> {
    pub endpoint: &'a endpoint::Endpoint,
    pub body: &'a Value,
    pub key: Option<&'a str>,
    pub network: Network,
    pub private: bool,
    pub collateral: &'a std::path::Path,
}

pub(super) struct Reply {
    pub result: Value,
    pub functions: std::result::Result<Vec<Function>, FunctionError>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Failure {
    Connection,
    TimedOut,
    SdkIdle(verified::Phase),
    Deadline,
    Rejected,
    Http(u16),
    Invalid,
    GatewayProof,
    ServingProof,
    EvidenceUnavailable,
    PlanSignIn,
    PlanUnavailable,
}

impl Failure {
    pub fn message(self) -> &'static str {
        match self {
            Self::Connection => "Die Verbindung zum Modellanbieter ist fehlgeschlagen.",
            Self::TimedOut => "Der Modellanbieter hat nicht rechtzeitig geantwortet.",
            Self::SdkIdle(phase) => phase.timeout_message(),
            Self::Deadline => "Die Modellanfrage hat die maximale Laufzeit überschritten.",
            Self::Http(401 | 403) => "Der Modellanbieter hat den Zugriff verweigert.",
            Self::Http(429) => "Der Modellanbieter begrenzt derzeit die Anfragen.",
            Self::Http(400..=499) | Self::Rejected => {
                "Der Modellanbieter hat die Anfrage abgelehnt."
            }
            Self::Http(_) => "Der Modellanbieter meldet einen Serverfehler.",
            Self::Invalid => "Das Modell hat keine vollständige Antwort geliefert.",
            Self::GatewayProof => {
                "Der TEE-Nachweis des Modellanbieters konnte nicht bestätigt werden."
            }
            Self::ServingProof => {
                "Der Nachweis für die konkrete Modellantwort konnte nicht bestätigt werden."
            }
            Self::EvidenceUnavailable => {
                "Der Zertifikatsdienst für den TEE-Nachweis ist derzeit nicht erreichbar."
            }
            Self::PlanSignIn => crate::chatgpt::REAUTH,
            Self::PlanUnavailable => {
                "Der ChatGPT-Plan ist derzeit nicht verfügbar oder sein Limit ist erreicht."
            }
        }
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        if error.kind() == std::io::ErrorKind::TimedOut {
            Self::TimedOut
        } else {
            Self::Connection
        }
    }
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
        .is_some_and(|kind| !verified_stream(kind))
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
    progress: impl FnMut(verified::Phase),
    mut notify: impl FnMut(Update<'_>) -> Result<()>,
) -> std::result::Result<Reply, Failure> {
    let body = request.body;
    if let Some(kind) = request.endpoint.verified(crate::text(body, "model")) {
        let mut result = tokio::time::timeout(
            Duration::from_secs(300),
            verified::run(kind, routes, &request, progress, notify),
        )
        .await
        .map_err(|_| Failure::Deadline)??;
        let functions = Stream::completed_functions(&mut result["choices"][0]);
        return Ok(Reply { result, functions });
    }
    let mut vendor_body;
    let protocol = if request.endpoint.chatgpt() {
        Protocol::Responses
    } else {
        Protocol::Chat
    };
    let body = if protocol == Protocol::Responses {
        vendor_body = responses::request(body).map_err(|_| Failure::Rejected)?;
        &vendor_body
    } else if request.endpoint.kind() == "venice" {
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
        return Err(Failure::Connection);
    }
    let _tunnel = routes.bind(request.network, &mut cmd).await?;
    if protocol == Protocol::Responses {
        cmd.args(["--write-out", "\nZentrale-HTTP:%{http_code}\n"]);
    }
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
    let bytes = Zeroizing::new(serde_json::to_vec(body).map_err(|_| Failure::Rejected)?);
    child.stdin.take().unwrap().write_all(&bytes).await?;
    drop(bytes);
    let mut lines = BufReader::new(child.stdout.take().unwrap().take(16 * 1024 * 1024 + 1)).lines();
    let mut bytes = 0;
    let mut stream = Stream::default();
    let mut last = 0;
    let mut reasoning = 0;
    let mut tick = tokio::time::Instant::now();
    loop {
        let line = tokio::time::timeout(RESPONSE_IDLE_LIMIT, lines.next_line())
            .await
            .map_err(|_| Failure::TimedOut)??;
        bytes += line.as_ref().map_or(0, |s| s.len() + 1);
        if bytes > 16 * 1024 * 1024 {
            return Err(Failure::Invalid);
        }
        if protocol == Protocol::Responses
            && let Some(status) = line
                .as_deref()
                .and_then(|s| s.strip_prefix("Zentrale-HTTP:"))
            && let Ok(status) = status.parse::<u16>()
            && status >= 400
        {
            return Err(if status == 401 {
                Failure::PlanSignIn
            } else {
                Failure::Http(status)
            });
        }
        if line.is_none() {
            let status = child.wait().await?;
            if !status.success() {
                return Err(match status.code() {
                    Some(22) => Failure::Rejected,
                    Some(28) => Failure::TimedOut,
                    _ => Failure::Connection,
                });
            }
        }
        let event = stream.line(protocol, line.as_deref());
        let visible = stream.visible_text();
        if visible.len() > 1_000_000 {
            return Err(Failure::Invalid);
        }
        if visible.len() > last && (last == 0 || tick.elapsed() >= Duration::from_millis(60)) {
            notify(Update::Preview(visible)).map_err(|_| Failure::Connection)?;
            last = visible.len();
            tick = tokio::time::Instant::now();
        } else if visible.is_empty() && event.is_none() {
            let (revision, tail) = stream.thinking();
            if revision != reasoning
                && (reasoning == 0 || tick.elapsed() >= Duration::from_millis(60))
            {
                notify(Update::Thinking(tail)).map_err(|_| Failure::Connection)?;
                reasoning = revision;
                tick = tokio::time::Instant::now();
            }
        }
        if let Some(event) = event {
            if protocol == Protocol::Responses {
                return responses::reply(&event);
            }
            return Ok(Reply {
                result: event["result"].clone(),
                functions: stream.take_functions(),
            });
        }
        if line.is_none() {
            return Err(Failure::Invalid);
        }
    }
}
