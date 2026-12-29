//! A one-shot SDK process receives secrets over stdin.
use crate::{
    Network,
    routes::{GuestNetwork, Routes},
};
use serde_json::{Value, json};
use std::{
    env,
    io::{Error, Result},
    path::Path,
    process::Stdio,
};
use tokio::{io::AsyncWriteExt, process::Command};
use zeroize::Zeroizing;

fn invalid() -> Error {
    Error::other("unable to start provider SDK")
}

#[derive(serde::Serialize)]
struct Payload<'a> {
    kind: &'a str,
    #[serde(rename = "apiKey")]
    key: &'a str,
    body: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    network: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    collateral: Option<Collateral<'a>>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Collateral<'a> {
    pub path: &'a Path,
    pub read_only: bool,
}

pub struct Worker {
    pub child: tokio::process::Child,
    _route: Option<GuestNetwork>,
}

pub async fn start(
    kind: &str,
    key: &str,
    body: &Value,
    routes: &Routes,
    network: Network,
    collateral: Option<Collateral<'_>>,
) -> Result<Worker> {
    let dir = env::var_os("ZENTRALE_INFERENCE_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "/opt/zentrale-inference".into());
    if !dir.is_absolute() {
        return Err(invalid());
    }
    let route = routes.guest(network).await?;
    let mut command =
        Command::new(env::var_os("ZENTRALE_NODE").unwrap_or_else(|| "/usr/local/bin/node".into()));
    if route.is_some() {
        zentrale_worker::egress::Egress::UnixOnly.enforce(command.as_std_mut())?;
    }
    let mut child = command
        .arg(dir.join("worker.mjs"))
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let network = route
        .as_ref()
        .map(|r| json!({"socket":r.socket,"username":r.username}));
    let bytes = Zeroizing::new(serde_json::to_vec(&Payload {
        kind,
        key,
        body,
        network,
        collateral,
    })?);
    child
        .stdin
        .take()
        .ok_or_else(invalid)?
        .write_all(&bytes)
        .await?;
    drop(bytes);

    Ok(Worker {
        child,
        _route: route,
    })
}
