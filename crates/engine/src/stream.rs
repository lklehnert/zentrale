//! Incremental SSE decoding. The host can stop reading at a terminal event.
//! Never expose an unfinished answer as a completed provider response.
use crate::chat::{list, text};
use crate::inference::{Protocol, Visible};
use serde_json::{json, Value};
use std::collections::HashSet;
use Protocol::*;

#[derive(Default)]
pub struct Stream {
    event: String,
    data: String,
    visible: Visible,
    open: HashSet<u64>,
    message: Value,
    usage: Value,
    finish: String,
    function: Option<Function>,
    invalid_function: bool,
}

/// Only the native tool dispatcher needs these fields. They never enter
/// the public text projection or the ordinary provider reply.
#[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
pub struct Function {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

impl Function {
    fn append(&mut self, call: &Value) -> Option<()> {
        if call["index"] != 0
            || (!call["type"].is_null() && call["type"] != "function")
            || !call["function"].is_object()
        {
            return None;
        }
        let function = &call["function"];
        for (target, fragment, max) in [
            (&mut self.id, &call["id"], 128),
            (&mut self.name, &function["name"], 64),
            (&mut self.arguments, &function["arguments"], 1024 * 1024),
        ] {
            if !fragment.is_null() {
                let s = fragment.as_str()?;
                if target.len() + s.len() > max {
                    return None;
                }
                target.push_str(s);
            }
        }
        Some(())
    }
}

impl Stream {
    /// Only call after a successful terminal event. Parallel calls are not
    /// requested, so a second call or a legacy format invalidates the batch.
    pub fn take_function(&mut self) -> Option<Function> {
        if self.finish != "tool_calls" || self.invalid_function {
            return None;
        }
        self.function.take().filter(|f| {
            crate::attachments::valid_id(&f.id) && !f.name.is_empty() && !f.arguments.is_empty()
        })
    }

    /// Completed SDK messages omit the index used by streaming deltas.
    /// Apply the same limits and single-call checks to both representations.
    pub fn completed_function(choice: &mut Value) -> Option<Function> {
        let mut stream = Self {
            finish: text(&choice["finish_reason"]).to_owned(),
            ..Default::default()
        };
        let message = choice.get_mut("message")?;
        let [call] = message
            .get_mut("tool_calls")?
            .as_array_mut()?
            .as_mut_slice()
        else {
            return None;
        };
        call.as_object_mut()?.entry("index").or_insert(0.into());
        stream.chat_delta(message);
        stream.take_function()
    }

    fn chat_delta(&mut self, delta: &Value) {
        self.visible.chat(delta);
        self.invalid_function |= !delta["function_call"].is_null();
        if delta["tool_calls"].is_null() {
            return;
        }
        match list(&delta["tool_calls"]) {
            [call] => {
                let f = self.function.get_or_insert_default();
                self.invalid_function |= f.append(call).is_none();
            }
            [] if delta["tool_calls"].is_array() => (),
            _ => self.invalid_function = true,
        }
    }

    pub fn visible_text(&self) -> &str {
        &self.visible.body
    }

    fn event(&mut self, line: Option<&str>) -> Option<(String, String)> {
        match line.map(|s| s.trim_start_matches('\u{feff}')) {
            Some("") | None => (),
            Some(s) => {
                if let Some(data) = s.strip_prefix("data:") {
                    if !self.data.is_empty() {
                        self.data.push('\n');
                    }
                    self.data.push_str(data.strip_prefix(' ').unwrap_or(data));
                } else if let Some(name) = s.strip_prefix("event:") {
                    self.event = name.trim().to_owned();
                }
                return None;
            }
        }
        Some((
            std::mem::take(&mut self.event),
            std::mem::take(&mut self.data),
        ))
    }

    pub fn gradio(&mut self, line: Option<&str>) -> Option<Value> {
        let (name, data) = self.event(line)?;
        if line.is_none() {
            return Some(interrupted());
        }
        match name.as_str() {
            "complete" => Some(
                match serde_json::from_str::<Value>(&data)
                    .ok()
                    .and_then(|v| v.get(0).cloned())
                {
                    Some(output)
                        if output.is_string()
                            || output
                                .as_array()
                                .is_some_and(|items| items.iter().all(Value::is_string)) =>
                    {
                        json!({"result":output})
                    }
                    _ => json!({"error":"the Gradio endpoint returned no compatible text result"}),
                },
            ),
            "error" => Some(
                json!({"error":"the Gradio Space could not finish. Check the endpoint and ZeroGPU quota"}),
            ),
            _ => None,
        }
    }

    pub fn line(&mut self, protocol: Protocol, line: Option<&str>) -> Option<Value> {
        let (name, data) = self.event(line)?;
        let eof = line.is_none();
        if data == "[DONE]" || data.is_empty() {
            return (eof || !data.is_empty()).then(|| self.end(protocol, false));
        }
        let mut event = match serde_json::from_str::<Value>(&data) {
            Ok(v) if v.is_object() => v,
            Err(e) if eof && e.is_eof() => return Some(interrupted()),
            _ => return Some(json!({"error":"invalid provider stream event"})),
        };
        if text(&event["type"]).is_empty() && !name.is_empty() {
            event["type"] = name.into();
        }
        let kind = text(&event["type"]);
        if !event["error"].is_null() || kind == "error" {
            return Some(json!({"failure":event}));
        }
        match protocol {
            Responses => match kind {
                "response.completed" if event["response"].is_object() => {
                    return Some(json!({"result":event["response"]}))
                }
                "response.completed" => {
                    return Some(json!({"error":"invalid completed provider response"}))
                }
                "response.failed" | "response.incomplete" => return Some(json!({"failure":event})),
                _ => (),
            },
            Messages => {
                let index = event["index"].as_u64().unwrap_or_default();
                match kind {
                    "message_start" => self.message = event["message"].take(),
                    "content_block_start" => {
                        self.open.insert(index);
                        self.visible.block(&event["content_block"]);
                    }
                    "content_block_delta" => {
                        if !self.open.contains(&index) {
                            return Some(
                                json!({"error":"provider streamed a missing content block"}),
                            );
                        }
                        self.visible.block(&event["delta"]);
                    }
                    "content_block_stop" => {
                        self.open.remove(&index);
                    }
                    "message_delta" => {
                        if !self.message.is_object() {
                            return Some(interrupted());
                        }
                        if !event["delta"].is_object() {
                            return Some(interrupted());
                        }
                        self.message["stop_reason"] = event["delta"]["stop_reason"].clone();
                        if !self.message["usage"].is_object() {
                            self.message["usage"] = json!({});
                        }
                        if let Some(fields) = event["usage"].as_object() {
                            self.message["usage"]
                                .as_object_mut()
                                .unwrap()
                                .extend(fields.clone());
                        }
                    }
                    "message_stop" => return Some(self.end(protocol, true)),
                    _ => (),
                }
            }
            Chat | Gemini => {
                let usage = protocol.usage_key();
                if !event[usage].is_null() {
                    self.usage = event[usage].take();
                }
                let (items, key) = if protocol == Chat {
                    ("choices", "finish_reason")
                } else {
                    ("candidates", "finishReason")
                };
                for item in list(&event[items]) {
                    if item["index"].as_i64().unwrap_or_default() != 0 {
                        continue;
                    }
                    if !text(&item[key]).is_empty() {
                        self.finish = text(&item[key]).to_owned();
                    }
                    if protocol == Chat {
                        self.chat_delta(&item["delta"])
                    } else {
                        self.visible.gemini(item)
                    }
                }
            }
        }
        eof.then(|| self.end(protocol, false))
    }

    fn end(&mut self, protocol: Protocol, stopped: bool) -> Value {
        let v = &self.visible;
        let mut data = json!({protocol.usage_key():self.usage});
        let reason = match protocol {
            Responses => return interrupted(),
            Messages => {
                if !stopped || !self.open.is_empty() || !self.message.is_object() {
                    return interrupted();
                }
                data = self.message.take();
                match text(&data["stop_reason"]) {
                    "model_context_window_exceeded" | "max_tokens" => {
                        text(&data["stop_reason"]).to_owned()
                    }
                    _ => {
                        let mut parts = vec![json!({"type":"text","text":v.body})];
                        if v.tool {
                            parts.push(json!({"type":"tool_use"}));
                        }
                        data["content"] = Value::Array(parts);
                        String::new()
                    }
                }
            }
            Chat | Gemini if self.finish.is_empty() => return interrupted(),
            Chat if matches!(
                self.finish.as_str(),
                "stop" | "tool_calls" | "function_call"
            ) =>
            {
                let mut message = json!({"content":v.body,"refusal":v.refusal});
                if v.tool {
                    message["function_call"] = true.into();
                }
                data["choices"] = json!([{"message":message,"finish_reason":self.finish}]);
                String::new()
            }
            Gemini if self.finish == "STOP" => {
                let mut parts = vec![json!({"text":v.body})];
                if v.tool {
                    parts.push(json!({"functionCall":true}));
                }
                data["candidates"] = json!([{"content":{"parts":parts}}]);
                String::new()
            }
            _ => self.finish.clone(),
        };
        json!({"result":data,"reason":reason})
    }
}
fn interrupted() -> Value {
    json!({"interrupted":true})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tool_arguments_are_separate_from_text_and_release_only_on_completion() {
        let mut s = Stream::default();
        for (delta, reason) in [
            (
                json!({"index":0,"type":"function","id":"c_1","function":{"name":"deliver_file","arguments":"{\"name\":"}}),
                Value::Null,
            ),
            (
                json!({"index":0,"function":{"arguments":"\"private.txt\"}"}}),
                json!("tool_calls"),
            ),
        ] {
            assert!(s.take_function().is_none());
            let chunk =
                json!({"choices":[{"delta":{"tool_calls":[delta]},"finish_reason":reason}]});
            s.line(Chat, Some(&format!("data: {chunk}")));
            assert!(s.line(Chat, Some("")).is_none());
        }
        let event = s.line(Chat, None).unwrap();
        assert!(!event.to_string().contains("private"));
        assert_eq!(s.visible_text(), "");
        let f = s.take_function().unwrap();
        assert_eq!(f.name, "deliver_file");
        assert_eq!(f.arguments, r#"{"name":"private.txt"}"#);
        for invalid in [
            json!({"index":1,"function":{}}),
            json!({"index":0,"function":{"arguments":123}}),
        ] {
            assert!(Function::default().append(&invalid).is_none());
        }
    }
    #[test]
    fn gradio_waits_for_a_complete_event_and_never_relays_errors() {
        let mut s = Stream::default();
        for line in [
            "event: generating",
            r#"data: ["partial"]"#,
            "",
            "event: heartbeat",
            "",
            "event: complete",
            r#"data: [["a","#,
            r#"data: "b"],123]"#,
        ] {
            assert!(s.gradio(Some(line)).is_none());
        }
        assert_eq!(s.gradio(Some("")).unwrap(), json!({"result":["a","b"]}));
        for line in ["event: error", "data: credential"] {
            assert!(s.gradio(Some(line)).is_none())
        }
        let err = s.gradio(Some("")).unwrap();
        assert!(err["error"].is_string() && !err.to_string().contains("credential"));
        assert_eq!(s.gradio(None).unwrap(), interrupted())
    }
    fn stream(protocol: Protocol, events: &[Value]) -> Value {
        let mut s = Stream::default();
        for event in events {
            assert!(s.line(protocol, Some(&format!("data: {event}"))).is_none());
            if let Some(reply) = s.line(protocol, Some("")) {
                return reply;
            }
        }
        s.line(protocol, None).unwrap()
    }
    #[test]
    fn only_a_terminal_reply_can_release_text() {
        let partial = json!({"choices":[{"delta":{"content":[{"type":"thinking","text":"private"},{"type":"text","text":"ok"}]}}]});
        assert_eq!(stream(Chat, std::slice::from_ref(&partial)), interrupted());
        let reply = stream(
            Chat,
            &[
                partial,
                json!({"choices":[{"delta":{"tool_calls":[{}]},"finish_reason":"tool_calls"},{"index":1,"delta":{"content":"other"}}]}),
                json!({"usage":{"prompt_tokens":4,"completion_tokens":2,"prompt_tokens_details":{"cached_tokens":0}}}),
            ],
        );
        let result = Chat.reply(&reply["result"]).unwrap();
        assert_eq!(result["text"], "ok");
        assert_eq!(result["unexpectedToolCall"], true);
        assert_eq!(result["cacheReadKnown"], true);
        assert_eq!(result["cacheWriteKnown"], false);
        assert_eq!(result["outputTokens"], 2);
    }
    #[test]
    fn thought_tokens_are_billed_but_never_rendered() {
        let reply = stream(
            Gemini,
            &[json!({"candidates":[{"content":{"parts":[
            {"thought":true,"text":"private"},{"text":"answer"},{"functionCall":{}}
        ]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":9,"candidatesTokenCount":2,"thoughtsTokenCount":7}})],
        );
        let result = Gemini.reply(&reply["result"]).unwrap();
        assert_eq!(result["text"], "answer");
        assert_eq!(result["unexpectedToolCall"], true);
        assert_eq!(result["outputTokens"], 9);
        let invalid = Gemini.usage(
            &json!({"promptTokenCount":1,"candidatesTokenCount":i64::MAX,"thoughtsTokenCount":1}),
        );
        assert_eq!(invalid["usageKnown"], false);
    }
    #[test]
    fn messages_require_closed_blocks_and_merge_incremental_usage() {
        let mut events = vec![
            json!({"type":"message_start","message":{"usage":{"input_tokens":3,"cache_read_input_tokens":9}}}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":"a"}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"b"}}),
        ];
        let stop = json!({"type":"message_stop"});
        events.push(stop.clone());
        assert_eq!(stream(Messages, &events), interrupted());
        events.pop();
        events.push(json!({"type":"content_block_stop","index":1}));
        events.push(json!({"type":"message_delta","delta":7}));
        assert_eq!(stream(Messages, &events), interrupted());
        events.pop();
        events.push(json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}));
        events.push(stop);
        let result = Messages
            .reply(&stream(Messages, &events)["result"])
            .unwrap();
        assert_eq!(result["text"], "ab");
        assert_eq!(result["inputTokens"], 12);
        assert_eq!(result["outputTokens"], 5);
    }
}
