//! Goose runs the agent loop. Only Zentrale has provider credentials, raw
//! history, network policy and tool grants. One process and bridge per turn.
use super::*;
use axum::{Router, body::Bytes};
use std::process::Stdio;
use tokio::{
    net::TcpListener,
    process::Child,
    sync::{mpsc, oneshot},
};
use zentrale_engine::{mcp, stream::Function};
use zentrale_worker::goose::Profile;

const FAILED: &str = "Goose hat den Agentenlauf unerwartet beendet.";
const INVALID: &str = "Goose hat eine unerwartete Werkzeuganfrage gesendet.";
type Reply = oneshot::Sender<Response>;

struct Bridge {
    bearer: String,
    catalog: String,
    requests: mpsc::Sender<(Value, Reply)>,
    pending: Mutex<Option<String>>,
}

impl Bridge {
    async fn exchange(&self, data: Value) -> Response {
        let (send, recv) = oneshot::channel();
        if self.requests.try_send((data, send)).is_ok()
            && let Ok(response) = recv.await
        {
            return response;
        }
        Status::GONE.into_response()
    }
}

async fn completion(
    State(b): State<Arc<Bridge>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if headers
        .get(h::AUTHORIZATION)
        .is_none_or(|v| v.as_bytes() != b.bearer.as_bytes())
        || body["model"] != "zentrale"
    {
        return Status::FORBIDDEN.into_response();
    }
    b.exchange(body).await
}

fn json_response(status: u16, data: String) -> Response {
    (
        Status::from_u16(status).unwrap(),
        [(h::CONTENT_TYPE, "application/json")],
        data,
    )
        .into_response()
}

async fn tools(State(b): State<Arc<Bridge>>, headers: HeaderMap, raw: Bytes) -> Response {
    if headers.contains_key(h::ORIGIN) {
        return Status::FORBIDDEN.into_response();
    }
    let Ok(data) = std::str::from_utf8(&raw) else {
        return Status::BAD_REQUEST.into_response();
    };
    match mcp::dispatch("chat", &b.catalog, "", data) {
        mcp::Action::Reply(code, data) => json_response(code, data),
        mcp::Action::Call(_, _) => {
            let Ok(body) = serde_json::from_str::<Value>(data) else {
                return Status::BAD_REQUEST.into_response();
            };
            // Goose echoes a fresh random tool call ID supplied over the
            // authenticated model connection. Consume it exactly once.
            {
                let mut pending = b.pending.lock().unwrap();
                if pending.is_none()
                    || pending.as_deref()
                        != body["params"]["_meta"]["agent-tool-call-request-id"].as_str()
                {
                    return Status::FORBIDDEN.into_response();
                }
                pending.take();
            }
            b.exchange(body).await
        }
    }
}

pub struct Agent {
    child: Child,
    _profile: Profile,
    server: tokio::task::JoinHandle<()>,
    bridge: Arc<Bridge>,
    events: mpsc::Receiver<(Value, Reply)>,
    model: Option<(Value, Reply)>,
}
impl Drop for Agent {
    fn drop(&mut self) {
        self.server.abort();
        let _ = self.child.start_kill();
    }
}

impl Agent {
    pub async fn start(body: &Value) -> Result<Self> {
        use tokio::io::AsyncWriteExt;
        let token = id()?;
        let profile = Profile::new(&id()?)
            .map_err(|_| "Goose benötigt einen temporären Speicher im Arbeitsspeicher.")?;
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|_| FAILED)?;
        let port = listener.local_addr().map_err(|_| FAILED)?.port();
        let catalog: Vec<_> = body["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| {
                let f = &t["function"];
                json!({"name":f["name"],"description":f["name"],"inputSchema":f["parameters"]})
            })
            .collect();
        let (requests, events) = mpsc::channel(1);
        let bridge = Arc::new(Bridge {
            bearer: format!("Bearer {token}"),
            catalog: json!(catalog).to_string(),
            requests,
            pending: Mutex::new(None),
        });
        let routes=Router::new()
            .route("/v1/models",get(||async{Json(json!({"object":"list","data":[{"id":"zentrale","object":"model","created":0,"owned_by":"zentrale"}]}))}))
            .route("/v1/chat/completions",post(completion))
            .route("/mcp",post(tools))
            .layer(DefaultBodyLimit::max(16*1024*1024))
            .with_state(bridge.clone());
        let command = profile
            .command(port, &token, !catalog.is_empty())
            .map_err(|e| {
                eprintln!("Goose isolation could not start ({:?})", e.kind());
                "Goose oder die Linux-Isolation ist nicht verfügbar."
            })?;
        let child = tokio::process::Command::from(command)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| FAILED)?;
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, routes).await;
        });
        let mut agent = Self {
            child,
            _profile: profile,
            server,
            bridge,
            events,
            model: None,
        };
        // Prefix input so a user slash command can never become a CLI directive.
        let prompt = body["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .find(|m| m["role"] == "user")
            .and_then(|m| m["content"].as_str())
            .unwrap_or("");
        let mut stdin = agent.child.stdin.take().ok_or(FAILED)?;
        stdin.write_all(b"Zentrale\n").await.map_err(|_| FAILED)?;
        stdin
            .write_all(prompt.as_bytes())
            .await
            .map_err(|_| FAILED)?;
        drop(stdin);
        agent.model = Some(agent.next().await?);
        Ok(agent)
    }

    async fn next(&mut self) -> Result<(Value, Reply)> {
        tokio::select! {
            event=self.events.recv()=>event.ok_or(FAILED.into()),
            _=self.child.wait()=>Err(FAILED.into()),
            _=tokio::time::sleep(Duration::from_secs(30))=>Err("Goose hat nicht rechtzeitig geantwortet.".into()),
        }
    }

    fn respond(reply: Reply, delta: Value, reason: &str) -> Result<()> {
        let chunk = json!({"id":"chatcmpl-zentrale","object":"chat.completion.chunk","created":now(),"model":"zentrale",
            "choices":[{"index":0,"delta":delta,"finish_reason":reason}]});
        reply
            .send(
                (
                    [(h::CONTENT_TYPE, "text/event-stream")],
                    format!("data: {chunk}\n\ndata: [DONE]\n\n"),
                )
                    .into_response(),
            )
            .map_err(|_| FAILED.into())
    }

    pub async fn finish(mut self, content: &str) -> Result<()> {
        let (_, reply) = self.model.take().ok_or(FAILED)?;
        Self::respond(reply, json!({"role":"assistant","content":content}), "stop")?;
        let status = tokio::time::timeout(Duration::from_secs(10), self.child.wait())
            .await
            .map_err(|_| FAILED)?
            .map_err(|_| FAILED)?;
        if status.success() {
            Ok(())
        } else {
            Err(FAILED.into())
        }
    }

    pub async fn dispatch(&mut self, f: &Function) -> Result<Invocation> {
        let (body, reply) = self.model.take().ok_or(FAILED)?;
        let name = body["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["function"]["name"].as_str())
            .find(|name| name.ends_with(&format!("__{}", f.name)))
            .ok_or(INVALID)?;
        let key = id()?;
        *self.bridge.pending.lock().unwrap() = Some(key.clone());
        Self::respond(
            reply,
            json!({"role":"assistant","tool_calls":[{"id":key,"type":"function","index":0,
            "function":{"name":name,"arguments":f.arguments}}]}),
            "tool_calls",
        )?;
        let (call, reply) = self.next().await?;
        let expected: Value = serde_json::from_str(&f.arguments).map_err(|_| INVALID)?;
        if call["method"] != "tools/call"
            || call["params"]["name"] != f.name
            || call["params"]["arguments"] != expected
        {
            return Err(INVALID.into());
        }
        Ok(Invocation {
            key,
            rpc: call["id"].to_string(),
            reply,
        })
    }

    pub async fn resume(
        &mut self,
        invocation: Invocation,
        output: Value,
        f: Function,
        body: &mut Value,
    ) -> Result<()> {
        // A receipt keeps the result in Zentrale. Goose can spool large
        // responses to a file or append turn metadata after a tool message.
        let receipt = json!({"completed":invocation.key}).to_string();
        invocation
            .reply
            .send(json_response(
                200,
                mcp::result(&invocation.rpc, &receipt, false),
            ))
            .map_err(|_| FAILED)?;
        let (next, reply) = self.next().await?;
        let acknowledged = next["messages"].as_array().is_some_and(|messages| {
            messages.iter().rev().any(|msg| {
                msg["role"] == "tool"
                    && msg["tool_call_id"] == invocation.key
                    && msg["content"] == receipt
            })
        });
        if !acknowledged {
            return Err(INVALID.into());
        }
        let messages = body["messages"].as_array_mut().ok_or(Error::Internal)?;
        messages.push(
            json!({"role":"assistant","content":null,"tool_calls":[{"id":f.id,"type":"function",
            "function":{"name":f.name,"arguments":f.arguments}}]}),
        );
        messages.push(json!({"role":"tool","tool_call_id":f.id,"content":output.to_string()}));
        self.model = Some((next, reply));
        Ok(())
    }
}

pub struct Invocation {
    key: String,
    rpc: String,
    reply: Reply,
}

/// Offline container readiness check. Exercise both directions of the
/// Goose bridge without opening the installation database or a provider.
pub async fn check() -> Result<()> {
    use zentrale_worker::goose::TOOL_LIMIT;
    let mut body =
        json!({"tools":tools::declarations(true),"messages":[{"role":"user","content":"Test"}]});
    let mut agent = Agent::start(&body).await?;
    for index in 0..TOOL_LIMIT {
        let function = Function {
            id: format!("probe-{index}"),
            name: "humanize_text".into(),
            arguments: json!({"texts":[format!("sample-{index}")],"network":true}).to_string(),
        };
        let invocation = agent.dispatch(&function).await?;
        // Cross Goose's large-result threshold on the last tool round.
        let text = if index + 1 == TOOL_LIMIT {
            "example ".repeat(26000)
        } else {
            format!("result-{index}")
        };
        let output = json!({"texts":[text]});
        let expected = output.to_string();
        agent
            .resume(invocation, output, function, &mut body)
            .await?;
        if body["messages"][2 * index + 2]["content"] != expected {
            return Err(INVALID.into());
        }
    }
    agent.finish("ok").await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn bridge_rejects_missing_bearer_and_replayed_tool_receipts() {
        let (send, mut recv) = mpsc::channel(1);
        let b = Arc::new(Bridge {
            bearer: "Bearer local".into(),
            catalog: r#"[{"name":"read"}]"#.into(),
            requests: send,
            pending: Mutex::new(Some("single-use".into())),
        });
        let denied = completion(
            State(b.clone()),
            HeaderMap::new(),
            Json(json!({"model":"zentrale"})),
        )
        .await;
        assert_eq!(denied.status(), Status::FORBIDDEN);
        let invoke = |key: &str| {
            let data = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
                "name":"read","_meta":{"agent-tool-call-request-id":key},"arguments":{}
            }});
            tools(
                State(b.clone()),
                HeaderMap::new(),
                Bytes::from(data.to_string()),
            )
        };
        assert_eq!(invoke("foreign").await.status(), Status::FORBIDDEN);
        assert!(recv.try_recv().is_err());
        let reply = async {
            let (_, sender) = recv.recv().await.unwrap();
            sender.send(Status::OK.into_response()).unwrap();
        };
        let (result, ()) = tokio::join!(invoke("single-use"), reply);
        assert_eq!(result.status(), Status::OK);
        assert_eq!(invoke("single-use").await.status(), Status::FORBIDDEN);
        assert!(recv.try_recv().is_err());
    }
}
