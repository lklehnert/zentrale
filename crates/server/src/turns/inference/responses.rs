//! Translate the existing Goose conversation and functions at the provider boundary.
use super::*;

const NAMESPACE: &str = "zentrale";

pub(super) fn request(chat: &Value) -> Result<Value> {
    let bad = "Die ChatGPT-Anfrage enthält ein nicht unterstütztes Nachrichtenformat.";
    let mut instructions = Vec::new();
    let mut input = Vec::new();
    for message in chat["messages"].as_array().ok_or(bad)? {
        let role = crate::text(message, "role");
        let content = &message["content"];
        match role {
            "system" | "developer" => {
                instructions.push(content.as_str().ok_or(bad)?);
            }
            "tool" => input.push(
                json!({"type":"function_call_output","call_id":message["tool_call_id"],
                "output":content.as_str().ok_or(bad)?}),
            ),
            "user" | "assistant" => {
                if let Some(text) = content.as_str().filter(|s| !s.is_empty()) {
                    input.push(json!({"type":"message","role":role,"content":text}));
                } else if let Some(parts) = content.as_array() {
                    let parts = parts
                        .iter()
                        .map(|part| {
                            if part["type"] != "text" || !part["text"].is_string() {
                                return Err(bad);
                            }
                            Ok(json!({"type":"input_text","text":part["text"]}))
                        })
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                    input.push(json!({"type":"message","role":role,"content":parts}));
                } else if role != "assistant" || !(content.is_null() || content.is_string()) {
                    return Err(bad.into());
                }
                for call in message["tool_calls"].as_array().into_iter().flatten() {
                    input.push(
                        json!({"type":"function_call","call_id":call["id"],"namespace":NAMESPACE,
                        "name":call["function"]["name"],"arguments":call["function"]["arguments"]}),
                    );
                }
            }
            _ => return Err(bad.into()),
        }
    }
    let mut body = json!({"model":chat["model"],"input":input,"store":false,"stream":true});
    if !instructions.is_empty() {
        body["instructions"] = instructions.join("\n\n").into();
    }
    if let Some(effort) = chat["reasoning_effort"].as_str() {
        body["reasoning"] = json!({"effort":effort});
    }
    if let Some(tools) = chat["tools"].as_array().filter(|tools| !tools.is_empty()) {
        let tools = tools
            .iter()
            .map(|tool| {
                let f = &tool["function"];
                json!({"type":"function","name":f["name"],"description":f["description"],
                "parameters":f["parameters"],"strict":false})
            })
            .collect::<Vec<_>>();
        body["tools"] = json!([{"type":"namespace","name":NAMESPACE,
            "description":"Tools available in this conversation.","tools":tools}]);
        body["parallel_tool_calls"] = false.into();
    }
    Ok(body)
}

pub(super) fn reply(event: &Value) -> std::result::Result<Reply, Failure> {
    use Failure::*;
    let failure = &event["failure"];
    let reason = if !failure.is_null() {
        let code = failure["response"]["error"]["code"]
            .as_str()
            .or_else(|| failure["error"]["code"].as_str())
            .or_else(|| failure["code"].as_str());
        match code {
            Some(
                "subscription_sharing_usage_limit_exceeded"
                | "subscription_sharing_usage_unavailable",
            ) => return Err(PlanUnavailable),
            _ if failure["response"]["incomplete_details"]["reason"] == "max_output_tokens" => {
                "length"
            }
            _ => return Err(Rejected),
        }
    } else {
        "stop"
    };
    let response = if reason == "length" {
        &failure["response"]
    } else {
        &event["result"]
    };
    let output = response["output"].as_array().ok_or(Invalid)?;
    let mut text = String::new();
    let mut refusal = String::new();
    let mut calls = Vec::new();
    for item in output {
        match crate::text(item, "type") {
            "message" => {
                for part in item["content"].as_array().ok_or(Invalid)? {
                    match crate::text(part, "type") {
                        "output_text" => text.push_str(crate::text(part, "text")),
                        "refusal" => refusal.push_str(crate::text(part, "refusal")),
                        _ => (),
                    }
                }
            }
            "function_call" => {
                let name = crate::text(item, "name");
                let name = name.strip_prefix("zentrale.").unwrap_or(name);
                if item["namespace"].as_str().is_some_and(|ns| ns != NAMESPACE) {
                    return Err(Invalid);
                }
                calls.push(json!({"type":"function","id":item["call_id"],
                    "function":{"name":name,"arguments":item["arguments"]}}));
            }
            "reasoning" => (),
            _ => return Err(Invalid),
        }
    }
    if text.len() > 1_000_000 {
        return Err(Invalid);
    }
    let mut choice = json!({"finish_reason":reason,"message":{"content":text,"refusal":refusal}});
    if !calls.is_empty() && reason != "length" {
        choice["finish_reason"] = "tool_calls".into();
        choice["message"]["tool_calls"] = calls.into();
    }
    let functions = Stream::completed_functions(&mut choice);
    if let Some(message) = choice["message"].as_object_mut() {
        message.remove("tool_calls");
    }
    let usage = &response["usage"];
    Ok(Reply {
        result: json!({"choices":[choice],"usage":{
            "prompt_tokens":usage["input_tokens"],"completion_tokens":usage["output_tokens"],
            "prompt_tokens_details":{"cached_tokens":usage["input_tokens_details"]["cached_tokens"]},
            "completion_tokens_details":{"reasoning_tokens":usage["output_tokens_details"]["reasoning_tokens"]}
        }}),
        functions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files;

    #[test]
    fn response_keeps_vm_references_and_tools_between_rounds() {
        let mut inputs = files::Inputs::default();
        let mut parts = vec![json!({"type":"text","text":"Describe this"})];
        inputs.append(
            &mut parts,
            files::Input::new("one.png".into(), b"\x89PNG\r\n\x1a\nsecret".to_vec()),
        );
        let chat = json!({"model":"example","messages":[
            {"role":"system","content":"Use tools as needed."},
            {"role":"user","content":parts},
            {"role":"assistant","content":null,"tool_calls":[{"id":"call_one","function":{"name":"run_shell","arguments":"{\"command\":\"file sample\"}"}}]},
            {"role":"tool","tool_call_id":"call_one","content":"Found."}
        ],"tools":[{"function":{"name":"run_shell","description":"Shell","parameters":{"type":"object"}}}]});
        let body = request(&chat).unwrap();
        assert_eq!(body["instructions"], "Use tools as needed.");
        let reference = &body["input"][0]["content"][1];
        assert_eq!(reference["type"], "input_text");
        assert!(
            reference["text"]
                .as_str()
                .unwrap()
                .contains("$ZENTRALE_INPUTS/1/one.png")
        );
        assert!(!body.to_string().contains("base64"));
        assert_eq!(body["input"][1]["namespace"], "zentrale");
        assert_eq!(body["input"][2]["call_id"], "call_one");
        assert_eq!(body["tools"][0]["tools"][0]["name"], "run_shell");
        assert_eq!(body["store"], false);
        assert!(body.get("max_output_tokens").is_none());
    }

    #[test]
    fn only_a_terminal_reply_yields_validated_function_calls() {
        assert!(matches!(
            reply(&json!({"interrupted":true})),
            Err(Failure::Invalid)
        ));
        let mut stream = Stream::default();
        stream.line(
            Protocol::Responses,
            Some(r#"data: {"type":"response.output_text.delta","delta":"Before the tool"}"#),
        );
        assert!(stream.line(Protocol::Responses, Some("")).is_none());
        assert_eq!(stream.visible_text(), "Before the tool");
        let event = json!({"type":"response.completed","response":{"output":[
            {"type":"function_call","namespace":"zentrale","name":"web_search","call_id":"call_one","arguments":"{\"query\":\"example\"}"}
        ],"usage":{"input_tokens":100,"output_tokens":10,"input_tokens_details":{"cached_tokens":20}}}});
        stream.line(Protocol::Responses, Some(&format!("data: {event}")));
        let reply = reply(&stream.line(Protocol::Responses, Some("")).unwrap()).unwrap();
        assert_eq!(reply.functions.unwrap()[0].id, "call_one");
        assert_eq!(
            reply.result["usage"]["prompt_tokens_details"]["cached_tokens"],
            20
        );
        assert!(
            reply.result["choices"][0]["message"]
                .get("tool_calls")
                .is_none()
        );
    }
}
