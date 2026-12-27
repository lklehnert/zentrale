//! Responses ↔ Chat Completions. A complete, verified generation must
//! validate as a unit before the first event can be returned to the agent.
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fmt::Write;

#[derive(Debug)]
pub struct Failure {
    pub status: u16,
    pub message: &'static str,
    // Only names taken from this request's declaration table can be logged.
    pub tool: Option<String>,
}
type Result<T> = std::result::Result<T, Failure>;

fn failure(status: u16, message: &'static str) -> Failure {
    Failure {
        status,
        message,
        tool: None,
    }
}
fn bad(message: &'static str) -> Failure {
    failure(400, message)
}
fn provider(message: &'static str) -> Failure {
    failure(502, message)
}
fn invalid(name: &str, message: &'static str) -> Failure {
    Failure {
        tool: Some(name.into()),
        ..provider(message)
    }
}
pub(crate) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
pub(crate) fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn alias(namespace: &str, name: &str) -> String {
    if namespace.is_empty() {
        name.into()
    } else {
        format!("{namespace}__{name}")
    }
}

fn declare(
    specs: &Value,
    ns: Option<&str>,
    tools: &mut Value,
    definitions: &mut Vec<Value>,
) -> Result<()> {
    for spec in list(specs) {
        let name = text(&spec["name"]);
        let kind = text(&spec["type"]);
        if kind == "namespace" {
            if ns.is_some() {
                return Err(bad("nested tool namespaces are unsupported"));
            }
            declare(&spec["tools"], Some(name), tools, definitions)?;
            continue;
        }
        // Hosted Responses-only tools cannot be run by a chat endpoint.
        if name.is_empty() || !matches!(kind, "custom" | "function") {
            continue;
        }
        let namespace = ns.unwrap_or_default();
        let key = alias(namespace, name);
        let tool = json!({"name":name,"namespace":namespace,"custom":kind=="custom"});
        if !tools[&key].is_null() {
            if tools[&key] != tool {
                return Err(bad("ambiguous tool name"));
            }
            continue;
        }
        let mut description = text(&spec["description"]).to_owned();
        let params = if kind == "custom" {
            let grammar = text(&spec["format"]["definition"]);
            if !grammar.is_empty() {
                description.push_str("\nInput grammar:\n");
                description.push_str(grammar)
            }
            json!({"type":"object","properties":{"input":{"type":"string"}},"required":["input"],"additionalProperties":false})
        } else {
            spec["parameters"].clone()
        };
        definitions.push(json!({"type":"function","function":{"name":key,"description":description,"parameters":params}}));
        tools[key] = tool;
    }
    Ok(())
}

fn content(value: &Value) -> Result<Value> {
    if value.is_string() {
        return Ok(value.clone());
    }
    let parts = value
        .as_array()
        .ok_or_else(|| bad("invalid message content"))?;
    let images = parts.iter().any(|p| p["type"] == "input_image");
    let mut plain = String::new();
    let mut mixed = Vec::new();
    for p in parts {
        match text(&p["type"]) {
            "input_text" | "output_text" | "text" => {
                let chunk = text(&p["text"]);
                if images {
                    mixed.push(json!({"type":"text","text":chunk}))
                } else {
                    plain.push_str(chunk)
                }
            }
            "input_image" => {
                let url = text(&p["image_url"]);
                if !url.starts_with("data:image/") {
                    return Err(bad("only inline image inputs are supported"));
                }
                mixed.push(json!({"type":"image_url","image_url":{"url":url}}));
            }
            _ => return Err(bad("unsupported message content")),
        }
    }
    Ok(if images {
        Value::Array(mixed)
    } else {
        Value::String(plain)
    })
}

// Only app-server developer instructions identify a private turn. User
// messages, tool output and a model-supplied marker cannot opt in.
fn private_turn(input: &Value) -> bool {
    let input = list(input);
    let developer = |s: &str| {
        input.iter().any(|m| {
            m["role"] == "developer"
                && list(&m["content"]).iter().any(|p| {
                    p["type"] == "input_text" && text(&p["text"]).lines().next() == Some(s)
                })
        })
    };
    developer(crate::instructions::BASE)
        && developer(crate::instructions::PRIVATE)
        && input.iter().any(|m| m["role"] == "user")
}

pub fn request(raw: &str, main: &str, reviewer: &str, side: bool) -> Result<String> {
    let req: Value = serde_json::from_str(raw).map_err(|_| bad("Invalid Responses request"))?;
    if !req.is_object() {
        return Err(bad("Invalid Responses request"));
    }
    let model = text(&req["model"]);
    if model.is_empty() || (model != main && model != reviewer) {
        return Err(failure(403, "Invalid model for session"));
    }
    if !req["previous_response_id"].is_null() {
        return Err(bad("full conversation history required"));
    }
    let mut chat = json!({"model":model,"stream":false});
    let mut tools = json!({});
    let mut defs = Vec::new();
    let mut messages = Vec::new();
    declare(&req["tools"], None, &mut tools, &mut defs)?;
    let instructions = text(&req["instructions"]);
    if !instructions.is_empty() {
        messages.push(json!({"role":"system","content":instructions}))
    }
    if let Some(input) = req["input"].as_str() {
        messages.push(json!({"role":"user","content":input}))
    }
    for item in list(&req["input"]) {
        let kind = if item["type"].is_null() {
            "message"
        } else {
            text(&item["type"])
        };
        match kind {
            "message" => {
                let role = match text(&item["role"]) {
                    "developer" => "system",
                    role @ ("system" | "assistant" | "user") => role,
                    _ => return Err(bad("unsupported message role")),
                };
                messages.push(json!({"role":role,"content":content(&item["content"])?}));
            }
            "function_call" | "custom_tool_call" => {
                let name = alias(text(&item["namespace"]), text(&item["name"]));
                let arguments = if kind == "custom_tool_call" {
                    json!({"input":item["input"]}).to_string()
                } else {
                    text(&item["arguments"]).into()
                };
                let call = json!({"id":item["call_id"],"type":"function","function":{"name":name,"arguments":arguments}});
                if !messages.last().is_some_and(|m| m["role"] == "assistant") {
                    messages.push(json!({"role":"assistant","content":null}))
                }
                let last = messages.last_mut().expect("assistant was added");
                if let Some(calls) = last["tool_calls"].as_array_mut() {
                    calls.push(call)
                } else {
                    last["tool_calls"] = Value::Array(vec![call])
                }
            }
            "function_call_output" | "custom_tool_call_output" => {
                let body = content(&item["output"])?;
                if !text(&item["call_id"]).trim().is_empty() {
                    messages
                        .push(json!({"role":"tool","tool_call_id":item["call_id"],"content":body}));
                } else if kind == "function_call_output"
                    && item["namespace"] == "agent"
                    && item["name"] == "goal_objective"
                {
                    // Resumed goals are context, without a corresponding tool invocation.
                    messages.push(json!({"role":"user","content":body}));
                } else {
                    return Err(bad("tool output without a call ID"));
                }
            }
            "additional_tools" => declare(&item["tools"], None, &mut tools, &mut defs)?,
            "reasoning" => (), // Opaque model-specific data.
            _ => return Err(bad("unsupported Responses input item")),
        }
    }
    // The question RPC is only handled for persistent main conversations.
    if side {
        tools
            .as_object_mut()
            .expect("tool registry")
            .remove("request_user_input");
        defs.retain(|d| d["function"]["name"] != "request_user_input");
    }
    let first = messages
        .first_mut()
        .ok_or_else(|| bad("empty conversation"))?;
    if !defs.is_empty() {
        if first["role"] == "system" {
            if let Value::String(s) = &mut first["content"] {
                s.push_str("\nFor tool calls, use only the exact function names supplied here, with unique call IDs. Use one JSON object per call and escape newlines, quotes and backslashes in code strings.");
            }
        }
        chat["tools"] = Value::Array(defs);
        if matches!(text(&req["tool_choice"]), "auto" | "none" | "required") {
            chat["tool_choice"] = req["tool_choice"].clone()
        }
    }
    chat["messages"] = Value::Array(messages);
    if !req["max_output_tokens"].is_null() {
        chat["max_tokens"] = req["max_output_tokens"].clone()
    }
    let effort = text(&req["reasoning"]["effort"]);
    if !matches!(effort, "" | "none") {
        chat["reasoning_effort"] = json!(effort)
    }
    let format = &req["text"]["format"];
    match text(&format["type"]) {
        "json_schema" => {
            let mut schema = json!({"name":format["name"],"schema":format["schema"]});
            if format["strict"].is_boolean() {
                schema["strict"] = format["strict"].clone()
            }
            chat["response_format"] = json!({"type":"json_schema","json_schema":schema})
        }
        "json_object" => chat["response_format"] = json!({"type":"json_object"}),
        _ => (),
    }
    // The host additionally verifies the provider, subagent header,
    // session type and live socket before attaching a transient display.
    let preview = req["stream"] == true
        && model == main
        && model != reviewer
        && chat["response_format"].is_null()
        && if side {
            private_turn(&req["input"])
        } else {
            !tools["attachment_read"].is_null() || !tools["attachment_restore"].is_null()
        };
    let mut data = json!({"stream":req["stream"]==true,"preview":preview});
    data["tools"] = tools;
    data["chat"] = chat;
    Ok(data.to_string())
}

// Decode objects and one extra layer of quoting. Never patch a truncated
// command, fill in missing arguments or invent a function or call ID.
pub(crate) fn arguments(value: &Value) -> Option<(String, Value)> {
    if value.is_object() {
        return Some((value.to_string(), value.clone()));
    }
    let args = value.as_str()?.trim();
    let encoded = if args.starts_with('"') {
        serde_json::from_str::<String>(args).ok()?
    } else {
        args.to_owned()
    };
    let parsed: Value = serde_json::from_str(&encoded).ok()?;
    parsed.is_object().then_some((encoded, parsed))
}

fn output(choice: &Value, tools: &Value, id: &str) -> Result<Vec<Value>> {
    match text(&choice["finish_reason"]) {
        "length" => return Err(provider("chat provider output limit reached")),
        "error" | "content_filter" => {
            return Err(provider("chat provider did not complete the response"))
        }
        _ => (),
    }
    let mut items = Vec::new();
    let message = &choice["message"];
    let mut value = &message["content"];
    let parts;
    if value.is_array() {
        parts = content(value).map_err(|e| provider(e.message))?;
        value = &parts;
    }
    let mut body = text(value);
    if body.is_empty() {
        body = text(&message["refusal"])
    }
    if !body.is_empty() {
        items.push(json!({"type":"message","id":format!("msg_{id}"),"status":"completed","role":"assistant",
            "content":[{"type":"output_text","text":body,"annotations":[]}]}))
    }
    let calls = &message["tool_calls"];
    if (!calls.is_null() && !calls.is_array())
        || (choice["finish_reason"] == "tool_calls" && list(calls).is_empty())
    {
        return Err(invalid("", "expected a tool_calls array with calls"));
    }
    let mut seen = HashSet::new();
    for (i, call) in list(calls).iter().enumerate() {
        let f = &call["function"];
        let alias = text(&f["name"]);
        let tool = &tools[alias];
        if !tool.is_object() {
            return Err(invalid("", "tool is not in the supplied list"));
        }
        let call_id = text(&call["id"]);
        if call_id.trim().is_empty() {
            return Err(invalid(alias, "missing call ID"));
        }
        if !seen.insert(call_id) {
            return Err(invalid(alias, "duplicate call ID"));
        }
        let (encoded, parsed) = arguments(&f["arguments"])
            .ok_or_else(|| invalid(alias, "arguments must be a JSON object"))?;
        let mut item = json!({"status":"completed","call_id":call_id,"id":format!("fc_{id}_{i}"),"name":tool["name"]});
        if !text(&tool["namespace"]).is_empty() {
            item["namespace"] = tool["namespace"].clone()
        }
        if tool["custom"] == true {
            if !parsed["input"].is_string() {
                return Err(invalid(alias, "custom tool requires a string input field"));
            }
            item["type"] = json!("custom_tool_call");
            item["input"] = parsed["input"].clone();
        } else {
            item["type"] = json!("function_call");
            item["arguments"] = Value::String(encoded);
        }
        items.push(item)
    }
    if items.is_empty() {
        return Err(provider("chat provider returned no usable output"));
    }
    Ok(items)
}

fn events(response: Value) -> String {
    let mut seq = 0;
    let mut body = String::new();
    let mut event = |name: &str, mut fields: Value| {
        fields["type"] = json!(name);
        fields["sequence_number"] = json!(seq);
        seq += 1;
        writeln!(body, "data: {fields}\n").expect("writing to a String");
    };
    event(
        "response.created",
        json!({"response":{"id":response["id"],"status":"in_progress","model":response["model"],"output":[]}}),
    );
    for (i, item) in list(&response["output"]).iter().enumerate() {
        if item["type"] == "message" {
            event(
                "response.output_item.added",
                json!({"output_index":i,"item":{"id":item["id"],"type":"message","role":"assistant","status":"in_progress","content":[]}}),
            );
            event(
                "response.output_text.delta",
                json!({"item_id":item["id"],"output_index":i,"content_index":0,"delta":item["content"][0]["text"]}),
            );
        }
        event(
            "response.output_item.done",
            json!({"output_index":i,"item":item}),
        );
    }
    let mut done = json!({});
    done["response"] = response;
    event("response.completed", done);
    body
}

pub fn response(model: &str, raw: &str, registry: &str, id: &str, stream: bool) -> Result<String> {
    let data: Value = serde_json::from_str(raw).map_err(|_| provider("invalid chat reply"))?;
    let tools: Value =
        serde_json::from_str(registry).map_err(|_| provider("invalid tool registry"))?;
    let choice = list(&data["choices"])
        .first()
        .ok_or_else(|| provider("chat provider returned no choices"))?;
    let mut result =
        json!({"id":format!("resp_{id}"),"object":"response","model":model,"status":"completed"});
    result["output"] = Value::Array(output(choice, &tools, id)?);
    let usage = &data["usage"];
    if usage.is_object() {
        let tokens = |n: &Value| n.as_u64().unwrap_or_default();
        let input = tokens(&usage["prompt_tokens"]);
        let output = tokens(&usage["completion_tokens"]);
        result["usage"] = json!({"input_tokens":input,"output_tokens":output,"total_tokens":input.saturating_add(output),
            "input_tokens_details":{"cached_tokens":tokens(&usage["prompt_tokens_details"]["cached_tokens"])},
            "output_tokens_details":{"reasoning_tokens":tokens(&usage["completion_tokens_details"]["reasoning_tokens"])}});
    }
    Ok(if stream {
        events(result)
    } else {
        result.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_tool_scope_and_stream_require_the_correct_instructions() {
        use crate::instructions::{BASE, PRIVATE};
        let mut req = json!({"model":"m","tools":[{"type":"function","name":"request_user_input"}],
            "input":[{"role":"developer","content":[{"type":"input_text","text":BASE}]},
                {"role":"developer","content":[{"type":"input_text","text":format!("{PRIVATE}\nOther instructions.")}]},
                {"role":"user","content":"question"}],"stream":true});
        let read = |r: &Value, side| {
            serde_json::from_str::<Value>(&request(&r.to_string(), "m", "", side).unwrap()).unwrap()
        };
        let data = read(&req, true);
        assert!(
            data["preview"] == true
                && data["tools"] == json!({})
                && data["chat"]["tools"].is_null()
        );
        let ordinary = read(&req, false);
        assert!(ordinary["preview"] == false && !ordinary["tools"]["request_user_input"].is_null());
        req["text"] = json!({"format":{"type":"json_object"}});
        assert_eq!(read(&req, true)["preview"], false);
        req["text"] = Value::Null;
        for role in ["user", "assistant"] {
            req["input"][1]["role"] = json!(role);
            assert_eq!(read(&req, true)["preview"], false);
        }
    }

    #[test]
    fn ambiguous_names_and_nested_namespaces_are_rejected() {
        let group =
            json!({"type":"namespace","name":"fs","tools":[{"type":"function","name":"read"}]});
        for tools in [
            json!([group, {"type":"function","name":"fs__read"}]),
            json!([{"type":"namespace","name":"","tools":[group]}]),
        ] {
            let req = json!({"model":"m","tools":tools,"input":"x"});
            assert_eq!(
                request(&req.to_string(), "m", "", false)
                    .unwrap_err()
                    .status,
                400
            );
        }
    }

    #[test]
    fn a_bad_call_prevents_all_output_and_does_not_echo_its_name() {
        let data = json!({"choices":[{"message":{"content":"private","tool_calls":[
            {"id":"a","function":{"name":"read","arguments":"{}"}},
            {"id":"b","function":{"name":"secret","arguments":"{}"}}
        ]}}]});
        let tools = json!({"read":{"name":"read"}});
        for stream in [false, true] {
            let error =
                response("m", &data.to_string(), &tools.to_string(), "id", stream).unwrap_err();
            assert_eq!(error.tool.as_deref(), Some(""));
            assert_eq!(error.message, "tool is not in the supplied list");
        }
    }

    #[test]
    fn events_are_contiguous_and_match_the_json_reply() {
        let data = json!({"choices":[{"message":{"content":"A\nB","tool_calls":[
            {"id":"a","function":{"name":"read","arguments":"{}"}},
            {"id":"b","function":{"name":"read","arguments":"{}"}}
        ]}}],"usage":{"prompt_tokens":12,"completion_tokens":9}});
        let render = |stream| {
            response(
                "m",
                &data.to_string(),
                r#"{"read":{"name":"read"}}"#,
                "id",
                stream,
            )
            .unwrap()
        };
        let reply: Value = serde_json::from_str(&render(false)).unwrap();
        let sse = render(true);
        let events: Vec<Value> = sse
            .trim_end()
            .split("\n\n")
            .map(|line| serde_json::from_str(line.strip_prefix("data: ").unwrap()).unwrap())
            .collect();
        for (i, event) in events.iter().enumerate() {
            assert_eq!(event["sequence_number"], i)
        }
        assert_eq!(events[0]["type"], "response.created");
        assert_eq!(events[2]["delta"], "A\nB");
        assert_eq!(events.last().unwrap()["response"], reply);
        assert_ne!(reply["output"][1]["id"], reply["output"][2]["id"]);
        assert_eq!(reply["usage"]["total_tokens"], 21);
    }
}
