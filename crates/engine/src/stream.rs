//! Incremental SSE decoding. The host can stop reading at a terminal event.
//! Never expose an unfinished answer as a completed provider response.
use crate::chat::{list, text};
use crate::inference::{Protocol, Visible};
use Protocol::*;
use serde_json::{Value, json};
use std::collections::HashSet;

mod dsml;
pub use dsml::{raw_calls, raw_tool_text, visible_preview};

#[derive(Default)]
pub struct Stream {
    event: String,
    data: String,
    visible: Visible,
    thinking: Thinking,
    open: HashSet<u64>,
    message: Value,
    usage: Value,
    finish: String,
    functions: Vec<Function>,
    invalid_function: bool,
    completed: bool,
}

/// A bounded tail of text explicitly exposed by the provider for live display.
#[derive(Default)]
pub struct Thinking {
    tail: String,
    revision: usize,
}

impl Thinking {
    pub fn push(&mut self, text: &str) {
        const LIMIT: usize = 4096;
        if text.is_empty() {
            return;
        }
        let start = text.ceil_char_boundary(text.len().saturating_sub(LIMIT));
        self.tail.push_str(&text[start..]);
        let start = self
            .tail
            .ceil_char_boundary(self.tail.len().saturating_sub(LIMIT));
        self.tail.drain(..start);
        self.revision += 1;
    }

    pub fn snapshot(&self) -> (usize, &str) {
        (self.revision, &self.tail)
    }

    fn delta(&mut self, delta: &Value) {
        if let Some(details) = delta["reasoning_details"]
            .as_array()
            .filter(|v| !v.is_empty())
        {
            for detail in details {
                match text(&detail["type"]) {
                    "reasoning.summary" => self.push(text(&detail["summary"])),
                    "reasoning.text" => self.push(text(&detail["text"])),
                    _ => {}
                }
            }
        } else if let Some(value) = delta["reasoning_content"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            self.push(value);
        } else {
            self.push(text(&delta["reasoning"]));
        }
    }
}

/// Only the native tool dispatcher needs these fields. They never enter
/// the public text projection or the ordinary provider reply.
#[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
pub struct Function {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FunctionError {
    FinishReason,
    InvalidFrame,
    EmptyBatch,
    InvalidId,
    MissingName,
    MalformedArguments,
}

impl Function {
    fn append(&mut self, call: &Value) -> Option<()> {
        if !call["type"].is_null() && call["type"] != "function" {
            return None;
        }
        let function = &call["function"];
        if !function.is_object() && !(function.is_null() && call["id"].is_string()) {
            return None;
        }
        let args = &function["arguments"];
        if args.is_object() {
            if !self.arguments.is_empty() {
                return None;
            }
            self.arguments = args.to_string();
            if self.arguments.len() > 1024 * 1024 {
                return None;
            }
        }
        for (target, fragment, max) in [
            (&mut self.id, &call["id"], 128),
            (&mut self.name, &function["name"], 64),
            (
                &mut self.arguments,
                if args.is_object() { &Value::Null } else { args },
                1024 * 1024,
            ),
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
    /// Only call after a successful terminal event.
    pub fn take_functions(&mut self) -> Result<Vec<Function>, FunctionError> {
        use FunctionError::*;
        if !self.completed {
            return Ok(Vec::new());
        }
        if !self.visible.tool && self.finish != "tool_calls" && !self.invalid_function {
            return Ok(Vec::new());
        }
        if self.finish != "tool_calls" {
            return Err(FinishReason);
        }
        if self.invalid_function {
            return Err(InvalidFrame);
        }
        let mut functions = std::mem::take(&mut self.functions);
        if functions.is_empty() {
            return Err(EmptyBatch);
        }
        for function in &mut functions {
            if !crate::attachments::valid_id(&function.id) {
                return Err(InvalidId);
            }
            if function.name.is_empty() {
                return Err(MissingName);
            }
            let raw = Value::String(std::mem::take(&mut function.arguments));
            function.arguments = crate::chat::arguments(&raw).ok_or(MalformedArguments)?.0;
        }
        Ok(functions)
    }

    /// Completed SDK messages omit the index used by streaming deltas.
    /// Apply the same checks to both representations.
    pub fn completed_functions(choice: &mut Value) -> Result<Vec<Function>, FunctionError> {
        let mut stream = Self {
            finish: text(&choice["finish_reason"]).to_owned(),
            completed: true,
            ..Default::default()
        };
        if let Some(calls) = choice
            .pointer_mut("/message/tool_calls")
            .and_then(Value::as_array_mut)
        {
            for (index, call) in calls.iter_mut().enumerate() {
                if let Some(object) = call.as_object_mut() {
                    object.entry("index").or_insert(index.into());
                }
            }
        }
        stream.chat_delta(&choice["message"]);
        stream.take_functions()
    }

    fn chat_delta(&mut self, delta: &Value) {
        self.visible.chat(delta);
        self.invalid_function |= !delta["function_call"].is_null();
        if let Some(calls) = delta["tool_calls"].as_array() {
            for call in calls {
                let Some(index) = call["index"]
                    .as_u64()
                    .filter(|i| *i <= self.functions.len() as u64)
                else {
                    self.invalid_function = true;
                    break;
                };
                let index = index as usize;
                if index == self.functions.len() {
                    self.functions.push(Function::default());
                }
                self.invalid_function |= self.functions[index].append(call).is_none();
            }
        } else if !delta["tool_calls"].is_null() {
            self.invalid_function = true;
        }
    }

    pub fn thinking(&self) -> (usize, &str) {
        self.thinking.snapshot()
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
                    return Some(json!({"result":event["response"]}));
                }
                "response.completed" => {
                    return Some(json!({"error":"invalid completed provider response"}));
                }
                "response.failed" | "response.incomplete" => return Some(json!({"failure":event})),
                "response.output_text.delta" => self.visible.body.push_str(text(&event["delta"])),
                "response.reasoning_summary_text.delta" if self.visible.body.is_empty() => {
                    self.thinking.push(text(&event["delta"]));
                }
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
                        let delta = &item["delta"];
                        self.chat_delta(delta);
                        if self.visible.body.is_empty() {
                            self.thinking.delta(delta);
                        }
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
                self.completed = true;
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
    fn thinking_is_bounded_and_separate_from_the_reply() {
        let mut stream = Stream::default();
        let chunks = [
            json!({"reasoning_content":"Frage prüfen"}),
            json!({"reasoning_details":[
                {"type":"reasoning.encrypted","data":"hidden"},
                {"type":"reasoning.summary","summary":" und beantworten"}
            ]}),
            json!({"content":"Antwort","reasoning":"ignored"}),
        ];
        for (index, delta) in chunks.into_iter().enumerate() {
            let finish = (index == 2).then_some("stop");
            let chunk = json!({"choices":[{"delta":delta,"finish_reason":finish}]});
            stream.line(Chat, Some(&format!("data: {chunk}")));
            assert!(stream.line(Chat, Some("")).is_none());
        }
        assert_eq!(stream.thinking(), (2, "Frage prüfen und beantworten"));
        let event = stream.line(Chat, None).unwrap();
        assert_eq!(
            event["result"]["choices"][0]["message"]["content"],
            "Antwort"
        );
        assert!(!event.to_string().contains("Frage prüfen"));
        stream.thinking.push(&"ä".repeat(3000));
        assert_eq!(stream.thinking(), (3, "ä".repeat(2048).as_str()));
    }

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
            assert!(s.take_functions().unwrap().is_empty());
            let chunk =
                json!({"choices":[{"delta":{"tool_calls":[delta]},"finish_reason":reason}]});
            s.line(Chat, Some(&format!("data: {chunk}")));
            assert!(s.line(Chat, Some("")).is_none());
        }
        let event = s.line(Chat, None).unwrap();
        assert!(!event.to_string().contains("private"));
        assert_eq!(s.visible_text(), "");
        let [f] = s.take_functions().unwrap().try_into().ok().unwrap();
        assert_eq!(f.name, "deliver_file");
        assert_eq!(f.arguments, r#"{"name":"private.txt"}"#);
        assert!(
            Function::default()
                .append(&json!({"function":{"arguments":123}}))
                .is_none()
        );
    }

    #[test]
    fn completed_and_streamed_batches_keep_every_call_in_order() {
        let first = json!({"id":"first","type":"function","function":{"name":"web_search","arguments":"{\"query\":\"one\"}"}});
        let second = json!({"id":"second","type":"function","function":{"name":"web_search","arguments":"{\"query\":\"two\"}"}});
        let mut completed = json!({"finish_reason":"tool_calls","message":{"tool_calls":[first.clone(),second.clone()]}});
        let calls = Stream::completed_functions(&mut completed).unwrap();
        assert_eq!(
            calls.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["first", "second"]
        );

        let mut stream = Stream::default();
        let mut first = first;
        let mut second = second;
        first["index"] = 0.into();
        second["index"] = 1.into();
        let chunk = json!({"choices":[{"delta":{"tool_calls":[first, second]},"finish_reason":"tool_calls"}]});
        stream.line(Chat, Some(&format!("data: {chunk}")));
        assert!(stream.take_functions().unwrap().is_empty());
        stream.line(Chat, Some(""));
        stream.line(Chat, None);
        let calls = stream.take_functions().unwrap();
        assert_eq!(
            calls.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["first", "second"]
        );
    }
    #[test]
    fn completed_tool_arguments_are_normalized_without_repairing_broken_json() {
        let choice = |args: Value| {
            json!({"finish_reason":"tool_calls","message":{"tool_calls":[{
                "id":"call_x", "type":"function", "function":{"name":"deliver_file","arguments":args}
            }]}})
        };
        for args in [
            json!({"name":"test.pdf"}),
            json!("\"{\\\"name\\\":\\\"test.pdf\\\"}\""),
        ] {
            let calls = Stream::completed_functions(&mut choice(args)).unwrap();
            assert_eq!(calls[0].arguments, r#"{"name":"test.pdf"}"#);
        }
        assert!(matches!(
            Stream::completed_functions(&mut choice(json!("{"))),
            Err(FunctionError::MalformedArguments)
        ));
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
