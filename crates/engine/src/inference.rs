//! Protocol boundary for auxiliary inference. Never accept credentials or
//! endpoint URLs. Streaming and ordinary replies share the same visible parts.
use crate::chat::{list, text};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::LazyLock;
use Protocol::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Responses,
    Chat,
    Messages,
    Gemini,
}

impl Protocol {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "/responses" => Responses,
            "/chat/completions" => Chat,
            "/messages" => Messages,
            ":generateContent" => Gemini,
            _ => return None,
        })
    }

    pub fn request(self, r: &Value) -> Value {
        let kind = text(&r["kind"]);
        let model = text(&r["model"]);
        let system = text(&r["system"]);
        let limit = r["limit"].as_u64().unwrap_or_default();
        let mut messages = vec![];
        if self == Chat && !system.is_empty() {
            messages.push(json!({"role":"system","content":system}));
        }
        for pair in list(&r["messages"]) {
            let role = match text(&pair[0]) {
                "event" | "context" => "user",
                "assistant" if self == Gemini => "model",
                other => other,
            };
            messages.push(if self == Gemini {
                json!({"role":role,"parts":[{"text":pair[1]}]})
            } else {
                json!({"role":role,"content":pair[1]})
            });
        }
        let mut body = match self {
            Responses => {
                json!({"model":model,"instructions":system,"input":messages,"tools":[],"prompt_cache_key":r["cache"],"store":false})
            }
            Gemini => json!({"contents":messages,"systemInstruction":{"parts":[{"text":system}]}}),
            _ => json!({"model":model,"messages":messages}),
        };
        match self {
            Responses => {
                if limit > 0 {
                    body["max_output_tokens"] = limit.into();
                }
                if r["device"] == true {
                    body["stream"] = true.into();
                }
            }
            Chat => {
                if !list(&r["stop"]).is_empty() {
                    body["stop"] = r["stop"].clone();
                }
                if limit > 0 {
                    body[if kind == "featherless" {
                        "max_completion_tokens"
                    } else {
                        "max_tokens"
                    }] = limit.into();
                }
            }
            Messages => {
                body["max_tokens"] = if limit == 0 { 8192 } else { limit }.into();
                if !system.is_empty() {
                    body["system"] = system.into();
                }
            }
            Gemini => {
                if limit > 0 {
                    body["generationConfig"]["maxOutputTokens"] = limit.into()
                }
            }
        }
        let requested = text(&r["effort"]);
        if !matches!(requested, "" | "default") {
            let level = crate::effort::resolve(kind, model, text(&r["levels"]), requested, false);
            if level != "default" {
                match self {
                    Chat if kind != "openrouter" => body["reasoning_effort"] = level.into(),
                    Responses | Chat => body["reasoning"] = json!({"effort":level}),
                    Messages if ADAPTIVE.is_match(model) => {
                        body["thinking"] = json!({"type":"adaptive"});
                        body["output_config"] = json!({"effort":level});
                    }
                    Messages => {
                        body["thinking"] =
                            json!({"type":"enabled","budget_tokens":budget(level,4096,6144)})
                    }
                    Gemini => {
                        body["generationConfig"]["thinkingConfig"] = if model.contains("gemini-3") {
                            json!({"thinkingLevel":level})
                        } else {
                            json!({"thinkingBudget":budget(level,8192,24576)})
                        }
                    }
                }
            }
        }
        body
    }

    // Unknown counts stay distinct from a measured zero. Anthropic excludes
    // cache reads and writes from input, Gemini separates thought tokens.
    pub fn usage(self, u: &Value) -> Value {
        let (input, output, details) = match self {
            Responses => ("input_tokens", "output_tokens", &u["input_tokens_details"]),
            Chat => (
                "prompt_tokens",
                "completion_tokens",
                &u["prompt_tokens_details"],
            ),
            Messages => ("input_tokens", "output_tokens", u),
            Gemini => ("promptTokenCount", "candidatesTokenCount", u),
        };
        let (read, write, long) = match self {
            Messages => (
                &u["cache_read_input_tokens"],
                &u["cache_creation_input_tokens"],
                &u["cache_creation"]["ephemeral_1h_input_tokens"],
            ),
            Gemini => (&u["cachedContentTokenCount"], &Value::Null, &Value::Null),
            _ => (
                &details["cached_tokens"],
                &details["cache_write_tokens"],
                &details["cache_write_tokens_details"]["ttl_12h_tokens"],
            ),
        };
        let tokens = |v: &Value| v.as_i64().filter(|n| *n >= 0);
        let mut i = tokens(&u[input]);
        let mut o = tokens(&u[output]);
        if self == Messages {
            for n in [read, write] {
                i = i.and_then(|v| v.checked_add(tokens(n).unwrap_or_default()));
            }
        } else if self == Gemini {
            o = o.and_then(|v| v.checked_add(tokens(&u["thoughtsTokenCount"]).unwrap_or_default()));
        }
        let mut result = json!({
            "inputTokens":i.unwrap_or_default(),"outputTokens":o.unwrap_or_default(),
            "usageKnown":i.is_some() && o.is_some(),
            "cacheReadKnown":tokens(read).is_some(),"cachedTokens":tokens(read).unwrap_or_default(),
            "cacheWriteKnown":tokens(write).is_some(),"cacheWriteTokens":tokens(write).unwrap_or_default(),
            "cacheWriteLongTokens":tokens(long).unwrap_or_default(),
        });
        if self == Chat && u["cost"].is_number() {
            result["cost"] = u["cost"].clone();
        }
        result
    }

    pub fn reply(self, data: &Value) -> Result<Value, &'static str> {
        let mut v = Visible::default();
        let (truncated, refused) = match self {
            Chat => {
                let choice = list(&data["choices"])
                    .first()
                    .ok_or("provider returned no choices")?;
                v.chat(&choice["message"]);
                let finish = text(&choice["finish_reason"]);
                v.tool |= matches!(finish, "tool_calls" | "function_call");
                (finish == "length", finish == "content_filter")
            }
            Gemini => {
                let candidate = list(&data["candidates"])
                    .first()
                    .ok_or("Gemini returned no candidates")?;
                v.gemini(candidate);
                (candidate["finishReason"] == "MAX_TOKENS", false)
            }
            Messages => {
                for part in list(&data["content"]) {
                    v.block(part);
                }
                let reason = text(&data["stop_reason"]);
                v.tool |= reason == "tool_use";
                (reason == "max_tokens", reason == "refusal")
            }
            Responses => {
                let mut refused = false;
                for item in list(&data["output"]) {
                    match text(&item["type"]) {
                        "message" => {
                            for part in list(&item["content"]) {
                                match text(&part["type"]) {
                                    "output_text" => v.body.push_str(text(&part["text"])),
                                    "refusal" => {
                                        refused = true;
                                        v.body.push_str(text(&part["refusal"]));
                                    }
                                    _ => (),
                                }
                            }
                        }
                        "function_call" | "custom_tool_call" => v.tool = true,
                        _ => (),
                    }
                }
                (false, refused)
            }
        };
        let mut result = self.usage(&data[self.usage_key()]);
        result["refused"] = (refused || !v.refusal.is_empty()).into();
        result["unexpectedToolCall"] = v.tool.into();
        result["truncated"] = truncated.into();
        result["text"] = if v.body.is_empty() { v.refusal } else { v.body }.into();
        Ok(result)
    }

    pub fn usage_key(self) -> &'static str {
        if self == Gemini {
            "usageMetadata"
        } else {
            "usage"
        }
    }
}

fn budget(level: &str, medium: u32, high: u32) -> u32 {
    match level {
        "minimal" | "low" => 1024,
        "medium" => medium,
        _ => high,
    }
}
static ADAPTIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|/)claude-(?:(?:opus|sonnet)-4[.-][678]|(?:opus|sonnet|haiku|fable|mythos)-5)(?:[.-]|$)").unwrap()
});

#[derive(Default)]
pub struct Visible {
    pub body: String,
    pub refusal: String,
    pub tool: bool,
}
impl Visible {
    pub fn block(&mut self, part: &Value) {
        match text(&part["type"]) {
            "text" | "text_delta" => self.body.push_str(text(&part["text"])),
            "tool_use" | "server_tool_use" => self.tool = true,
            _ => (),
        }
    }
    pub fn gemini(&mut self, candidate: &Value) {
        for part in list(&candidate["content"]["parts"]) {
            if part["thought"] != true {
                self.body.push_str(text(&part["text"]));
            }
            self.tool |= !part["functionCall"].is_null();
        }
    }
    pub fn chat(&mut self, message: &Value) {
        self.body.push_str(text(&message["content"]));
        for part in list(&message["content"]) {
            if part["type"] == "text" {
                self.block(part);
            }
        }
        self.refusal.push_str(text(&message["refusal"]));
        self.tool |=
            !list(&message["tool_calls"]).is_empty() || !message["function_call"].is_null();
    }
}
