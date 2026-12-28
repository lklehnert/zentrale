//! Translate an app-server item once for both live and recovered transcripts.
//! Only known public activity fields cross the boundary. Never store raw items.
use crate::chat::{list, text};
use serde_json::{json, Value};

const ARGS: usize = 4096;
const OUTPUT: usize = 8192;

fn clip(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_owned();
    }
    let head = s.floor_char_boundary(n / 2);
    let tail = s.ceil_char_boundary(s.len() - (n - head));
    format!("{}\n[... output omitted ...]\n{}", &s[..head], &s[tail..])
}

fn bounded(value: Value, limit: usize) -> Value {
    let s = value.to_string();
    if s.len() <= limit {
        value
    } else {
        Value::String(format!(
            "{}…",
            &s[..s.floor_char_boundary(limit - "…".len())]
        ))
    }
}

fn output(v: &Value) -> String {
    let mut result = String::new();
    for item in list(v) {
        if matches!(text(&item["type"]), "inputText" | "text") {
            if !result.is_empty() {
                result.push('\n')
            }
            result.push_str(text(&item["text"]));
            if result.len() >= OUTPUT {
                break;
            }
        }
    }
    result
}

fn changes(items: &Value) -> Value {
    let mut paths = Vec::new();
    let mut input = String::new();
    for change in list(items) {
        let path = text(&change["path"]);
        paths.push(path);
        let diff = text(&change["diff"]);
        if input.len() < 3072 && !diff.is_empty() {
            let snippet = clip(diff, 3072 - input.len());
            if !input.is_empty() {
                input.push('\n')
            }
            input.push_str(path);
            input.push('\n');
            input.push_str(&snippet);
        }
    }
    json!({"path":paths.join(", "),"input":input})
}

fn arguments(tool: &str, v: &Value) -> Value {
    if tool == "humanize_text" {
        let count = list(&v["texts"]).len() + usize::from(!text(&v["text"]).is_empty());
        json!({"network":v["network"]==true,"passages":count})
    } else {
        v.clone()
    }
}

fn public_tool(tool: &str) -> &str {
    match tool {
        "spawnAgent" => "spawn_agent",
        "wait" => "wait_agent",
        "sendInput" | "sendMessage" | "followupTask" => "steer_agent",
        "closeAgent" => "close_agent",
        "interruptAgent" => "interrupt_agent",
        "resumeAgent" => "resume_agent",
        "listAgents" => "list_agents",
        _ => "coordinate_agents",
    }
}

pub fn message(raw: &str, agent: &str, id: &str, done: bool) -> Option<Value> {
    let item: Value = serde_json::from_str(raw).ok()?;
    let kind = text(&item["type"]);
    let status = text(&item["status"]);
    let tool = text(&item["tool"]);
    let mut args = Value::Null;
    let mut result = Value::Null;
    let mut failure = String::new();
    let name = match kind {
        "commandExecution" => {
            args = json!({"command":text(&item["command"]),"workdir":text(&item["cwd"])});
            if status != "inProgress" {
                result = json!({"output":clip(text(&item["aggregatedOutput"]),ARGS),"status":status,"exitCode":item["exitCode"]});
            }
            if status == "declined" {
                failure = "auto-approval denied: the agent declined this command".into()
            }
            "exec"
        }
        "imageView" => {
            args = json!({"path":text(&item["path"])});
            "view_image"
        }
        "fileChange" => {
            args = changes(&item["changes"]);
            "apply_patch"
        }
        "plan" => {
            result = json!(text(&item["text"]));
            "update_plan"
        }
        "contextCompaction" => "context_compact",
        "collabAgentToolCall" => public_tool(tool),
        "functionCallOutput" => match text(&item["name"]) {
            name @ ("tool_search" | "get_goal" | "create_goal" | "update_goal") => {
                result = item["output"].clone();
                name
            }
            "thread_history" => "history",
            _ => return None,
        },
        "webSearch" => {
            let action = &item["action"];
            if matches!(text(&action["type"]), "openPage" | "findInPage") {
                args = json!({"url":text(&action["url"]),"pattern":text(&action["pattern"])});
                "web_read"
            } else {
                let mut query = text(&action["query"]).to_owned();
                if query.is_empty() {
                    query = list(&action["queries"])
                        .iter()
                        .map(text)
                        .collect::<Vec<_>>()
                        .join(", ");
                }
                if query.is_empty() {
                    query = text(&item["query"]).to_owned();
                }
                args = json!({"query":query});
                if !item["results"].is_null() {
                    result = json!({"results":item["results"]})
                }
                "web_search"
            }
        }
        "mcpToolCall" => {
            args = arguments(tool, &item["arguments"]);
            failure = clip(text(&item["error"]["message"]), 1024);
            let reply = &item["result"];
            if !reply.is_null() {
                result = if reply["structuredContent"].is_null() {
                    json!(output(&reply["content"]))
                } else {
                    reply["structuredContent"].clone()
                };
            }
            tool
        }
        "dynamicToolCall" if item["namespace"].is_null() || item["namespace"] == "" => {
            args = arguments(tool, &item["arguments"]);
            let raw = output(&item["contentItems"]);
            if status == "failed" || item["success"] == false {
                failure = if raw.is_empty() {
                    "failed".into()
                } else {
                    clip(&raw, 1024)
                }
            } else if raw.len() > OUTPUT {
                result = json!(clip(&raw, OUTPUT))
            } else if !raw.is_empty() {
                result = serde_json::from_str(&raw).unwrap_or(Value::String(raw))
            }
            tool
        }
        _ => return None,
    };
    if name.is_empty() {
        return None;
    }
    if failure.is_empty() {
        failure = match status {
            "declined" => "auto-approval denied: the agent declined this action",
            "failed" if kind != "commandExecution" => "failed",
            "interrupted" | "cancelled" | "canceled" | "timed_out" => status,
            _ => "",
        }
        .into()
    }
    let wire = json!({"name":name,"id":id,"arguments":bounded(args,ARGS)});
    let mut message =
        json!({"toolName":name,"wire":wire.to_string(),"content":r#"{"status":"running"}"#});
    if done {
        let file = &result["attachment"];
        if failure.is_empty()
            && matches!(
                name,
                "deliver_file" | "huggingface_dataset_download" | "share_download"
            )
            && file["agentId"] == agent
            && text(&file["id"]).starts_with("delivered-")
        {
            message["attachments"] = json!([file]);
        }
        message["content"] =
            Value::String(json!({"result":bounded(result,OUTPUT),"error":failure}).to_string());
    }
    Some(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn project(v: Value) -> Value {
        message(&v.to_string(), "owner", "step", true).unwrap()
    }
    #[test]
    fn replay_never_turns_private_content_into_arguments() {
        for kind in ["dynamicToolCall", "mcpToolCall"] {
            for args in [
                json!({"texts":["draft","draft"],"network":true}),
                json!({"texts":"draft"}),
                json!("draft"),
            ] {
                let output = project(json!({"type":kind,"tool":"humanize_text","arguments":args}));
                assert!(!text(&output["wire"]).contains("draft"));
            }
        }
        for item in [
            json!({"type":"reasoning","text":"hidden"}),
            json!({"type":"dynamicToolCall","namespace":"untrusted","tool":"test"}),
        ] {
            assert!(message(&item.to_string(), "owner", "step", true).is_none());
        }
    }

    #[test]
    fn only_a_successful_delivery_in_this_chat_can_attach_a_file() {
        for (agent, id, status, attached) in [
            ("owner", "delivered-1", "completed", true),
            ("other", "delivered-1", "completed", false),
            ("owner", "upload", "completed", false),
            ("owner", "delivered-1", "failed", false),
        ] {
            let reply = json!({"attachment":{"id":id,"agentId":agent}});
            let m = project(
                json!({"type":"dynamicToolCall","tool":"deliver_file","status":status,"contentItems":[{"type":"inputText","text":reply.to_string()}]}),
            );
            assert_eq!(m["attachments"].is_array(), attached);
        }
    }

    #[test]
    fn previews_are_unicode_safe_and_bounded() {
        let text = "€🌍".repeat(9000);
        let item =
            project(json!({"type":"commandExecution","command":text,"aggregatedOutput":text}));
        assert!(item["wire"].as_str().unwrap().len() < ARGS + 100);
        assert!(item["content"].as_str().unwrap().len() < OUTPUT + 100);
        assert!(item["content"].as_str().unwrap().contains("output omitted"));
    }
}
