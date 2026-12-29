//! Tinfoil web search uses the attested SDK transport and structured MCP output.
use super::{MAX_RESULTS, MAX_SNIPPET_CHARS};
use crate::sdk;
use serde_json::{Value, json};
use std::io::{Error, Result};
use tokio::io::AsyncReadExt;

fn invalid() -> Error {
    Error::other("verified search failed")
}

pub(super) async fn call(
    routes: &crate::routes::Routes,
    network: crate::Network,
    key: &str,
    query: &str,
) -> Result<Value> {
    let request = json!({"name":"search","arguments":{
        "query":query,"max_results":MAX_RESULTS,"max_content_chars":MAX_SNIPPET_CHARS
    }});
    let mut worker = sdk::start("tinfoil-web", key, &request, routes, network, None).await?;
    let child = &mut worker.child;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .ok_or_else(invalid)?
        .take(1_048_577)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() > 1_048_576 || !child.wait().await?.success() {
        return Err(invalid());
    }
    let mut reply: Value = serde_json::from_slice(&bytes)?;
    if reply["status"] != 200 {
        return Err(invalid());
    }
    Ok(reply["result"].take())
}
