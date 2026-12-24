//! The session socket serves one pinned Codex client. Each authenticated
//! endpoint has a fixed catalog, JSON responses and no session or event feed.
use crate::chat::{list, text};
use serde_json::{json, Value};

const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub enum Action {
    Reply(u16, String),
    Call(String, String),
}

fn reply(id: &Value, result: Value) -> Action {
    Action::Reply(
        200,
        json!({"jsonrpc":"2.0","id":id,"result":result}).to_string(),
    )
}

fn error(id: &Value, code: i32, message: &str) -> Action {
    Action::Reply(
        if id.is_null() { 400 } else { 200 },
        json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}).to_string(),
    )
}

pub fn dispatch(server: &str, catalog: &str, version: &str, raw: &str) -> Action {
    let bad = || error(&Value::Null, -32600, "Invalid request");
    if !version.is_empty() && !VERSIONS.contains(&version) {
        return bad();
    }
    let Ok(req) = serde_json::from_str::<Value>(raw) else {
        return error(&Value::Null, -32700, "Parse error");
    };
    let params = &req["params"];
    let Some(method) = req["method"].as_str() else {
        return bad();
    };
    if req["jsonrpc"] != "2.0" || !(params.is_null() || params.is_object()) {
        return bad();
    }
    let id = &req["id"];
    if method.starts_with("notifications/") && req.get("id").is_none() {
        return Action::Reply(202, String::new());
    }
    if !id.is_string() && !id.is_i64() && !id.is_u64() {
        return bad();
    }
    let invalid = || error(id, -32602, "Invalid parameters");
    match method {
        "initialize" => {
            let Some(v) = params["protocolVersion"].as_str() else {
                return invalid();
            };
            let version = if VERSIONS.contains(&v) {
                v
            } else {
                VERSIONS[0]
            };
            reply(
                id,
                json!({"protocolVersion":version,"capabilities":{"tools":{}},
                "serverInfo":{"name":format!("zentrale-{server}"),"version":"1"}}),
            )
        }
        "ping" => reply(id, json!({})),
        "resources/list" => reply(id, json!({"resources":[]})),
        "resources/templates/list" => reply(id, json!({"resourceTemplates":[]})),
        "prompts/list" => reply(id, json!({"prompts":[]})),
        "tools/list" | "tools/call" => {
            let Ok(tools) = serde_json::from_str::<Vec<Value>>(catalog) else {
                return error(id, -32603, "Invalid tool catalog");
            };
            if method == "tools/list" {
                return reply(id, json!({"tools":tools}));
            }
            let name = text(&params["name"]);
            let Some(spec) = tools.iter().find(|t| !name.is_empty() && t["name"] == name) else {
                return error(id, -32602, "Unknown tool");
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !args.is_object()
                || list(&spec["inputSchema"]["required"])
                    .iter()
                    .any(|key| args.get(text(key)).is_none())
            {
                return invalid();
            }
            Action::Call(name.into(), json!({"id":id,"arguments":args}).to_string())
        }
        _ => error(id, -32601, "Method not found"),
    }
}

pub fn result(id: &str, raw: &str, failed: bool) -> String {
    let id = serde_json::from_str::<Value>(id).unwrap_or_default();
    let value = serde_json::from_str::<Value>(raw).unwrap_or_default();
    let mut result = json!({"content":[{"type":"text","text":value.as_str().unwrap_or(raw)}]});
    if failed {
        result["isError"] = true.into()
    } else if !value.is_string() {
        result["structuredContent"] = value;
    }
    json!({"jsonrpc":"2.0","id":id,"result":result}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    const TOOLS: &str = r#"[{"name":"read","inputSchema":{"type":"object","required":["path"]}}]"#;

    #[test]
    fn only_a_declared_call_with_a_receipt_can_dispatch() {
        let good = json!({"jsonrpc":"2.0","method":"tools/call","id":0,"params":{"name":"read","arguments":{"path":"a"}}});
        let run = |request: &Value| dispatch("test", TOOLS, "", &request.to_string());
        assert!(matches!(run(&good),Action::Call(n,_) if n=="read"));
        for (ptr, v) in [
            ("/id", Value::Null),
            ("/id", json!(1.5)),
            ("/params/name", json!("write")),
            ("/params/arguments", json!({})),
            ("/params/arguments", json!([])),
            ("/method", json!("notifications/tools/call")),
        ] {
            let mut bad = good.clone();
            *bad.pointer_mut(ptr).unwrap() = v;
            assert!(matches!(run(&bad), Action::Reply(_, _)));
        }
        assert!(matches!(run(&json!([good])), Action::Reply(400, _)));
        assert!(matches!(
            run(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})),
            Action::Reply(202, _)
        ));
    }
}
