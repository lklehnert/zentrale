//! Policy for outbound provider bodies. Borrow untouched fields, including
//! arbitrary-precision tool arguments and opaque encrypted reasoning.
use crate::provider::{profile, DEVICE_ENDPOINT};
use serde_json::value::{to_raw_value, RawValue};
use std::collections::BTreeMap;

// The isolated worker receives only the selected web mode. Credentials are
// never passed to this decision or to the worker.
#[repr(C)]
#[derive(Default)]
pub struct Route {
    pub web: u8,
    pub responses: bool,
    pub trusted: bool,
    pub guarded: bool,
}
pub fn route(kind: &str, url: &str, auth: &str, web: bool, has_key: bool) -> Route {
    let Some(p) = profile(kind) else {
        return Route::default();
    };
    let endpoint = url.trim_end_matches('/');
    let official = endpoint == p.endpoint;
    let device = kind == "openai"
        && (endpoint == DEVICE_ENDPOINT || endpoint.is_empty() && auth == "device");
    let trusted = match kind {
        "openai" => official || endpoint == DEVICE_ENDPOINT,
        "openrouter" => official,
        _ => false,
    };
    let web = match kind {
        _ if !web => 0,
        "openai" if device => 2,
        "openai" if official || endpoint.is_empty() => 1,
        "openrouter" if has_key && (official || endpoint.is_empty()) => 3,
        _ => 0,
    };
    Route {
        web,
        responses: matches!(kind, "openai" | "openrouter" | "litellm" | "opencode"),
        trusted,
        guarded: profile("openrouter").is_some_and(|p| endpoint == p.endpoint),
    }
}

type Fields<'a> = BTreeMap<String, &'a RawValue>;

fn fields<'a>(input: &Fields<'a>, name: &str) -> Fields<'a> {
    input
        .get(name)
        .and_then(|v| serde_json::from_str(v.get()).ok())
        .unwrap_or_default()
}

pub fn prepare(
    raw: &str,
    provider: &str,
    review_model: &str,
    effort: &str,
    search: bool,
    web: bool,
    no_tools: bool,
) -> Option<String> {
    let mut body: Fields = serde_json::from_str(raw).ok()?;
    if no_tools {
        if search {
            return None;
        }
        body.remove("tools");
        body.remove("tool_choice");
        body.remove("parallel_tool_calls");
    }
    // Search has a separate API contract. Never forward the supplied history,
    // extra tools, credentials or arbitrary future fields along with commands.
    if search {
        if fields(&body, "commands").is_empty() {
            return None;
        }
        body.retain(|name, _| {
            matches!(
                name.as_str(),
                "commands" | "id" | "model" | "settings" | "max_output_tokens"
            )
        });
        body.insert("input".into(), serde_json::from_str("[]").ok()?);
        return serde_json::to_string(&body).ok();
    }
    let (model, reasoning);
    if !effort.is_empty() {
        if review_model.is_empty() {
            return None;
        }
        model = to_raw_value(review_model).ok()?;
        body.insert("model".into(), &model);
        let mut options = fields(&body, "reasoning");
        let value;
        if effort == "default" {
            options.remove("effort");
        } else {
            value = to_raw_value(effort).ok()?;
            options.insert("effort".into(), &value);
        }
        reasoning = to_raw_value(&options).ok()?;
        body.insert("reasoning".into(), &reasoning);
    }
    let (routing, tools);
    match provider {
        "openrouter" => {
            let mut options = fields(&body, "provider");
            options.insert("zdr".into(), serde_json::from_str("true").ok()?);
            routing = to_raw_value(&options).ok()?;
            body.insert("provider".into(), &routing);
            body.insert("store".into(), serde_json::from_str("false").ok()?);
            if web && !no_tools && effort.is_empty() {
                if let Some(mut list) = body
                    .get("tools")
                    .and_then(|v| serde_json::from_str::<Vec<&RawValue>>(v.get()).ok())
                    .filter(|v| !v.is_empty())
                {
                    for definition in [
                        r#"{"type":"openrouter:web_search"}"#,
                        r#"{"type":"openrouter:web_fetch"}"#,
                    ] {
                        list.push(serde_json::from_str(definition).ok()?);
                    }
                    tools = to_raw_value(&list).ok()?;
                    body.insert("tools".into(), &tools);
                }
            }
        }
        "litellm" => {
            body.insert("no-log".into(), serde_json::from_str("true").ok()?);
        }
        _ => {}
    }
    serde_json::to_string(&body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    #[test]
    fn read_only_dialogue_exposes_no_tools_even_if_the_worker_declares_them() {
        let raw = r#"{"input":"hi","tools":[{"name":"request_user_input","type":"function"}],"tool_choice":"required","parallel_tool_calls":true}"#;
        for kind in ["openai", "openrouter", "redpill"] {
            let reply = prepare(raw, kind, "", "", false, true, true).unwrap();
            let body: Value = serde_json::from_str(&reply).unwrap();
            for key in ["tools", "tool_choice", "parallel_tool_calls"] {
                assert!(body.get(key).is_none())
            }
            assert_eq!(body["input"], "hi");
        }
    }
    #[test]
    fn provider_endpoint_must_match_its_profile() {
        for kind in ["openai", "openrouter"] {
            let endpoint = profile(kind).unwrap().endpoint;
            assert!(route(kind, endpoint, "api", false, true).trusted);
            for other in ["openai", "openrouter", "litellm", "opencode"]
                .into_iter()
                .filter(|v| *v != kind)
            {
                let target = route(other, endpoint, "api", true, true);
                assert!(!target.trusted);
                assert_eq!(target.web, 0);
            }
            assert_eq!(
                route(kind, &format!("{endpoint}.invalid"), "api", true, true).web,
                0
            );
        }
    }

    #[test]
    fn raw_provider_fields_and_review_scope_survive_privacy_settings() {
        let raw = r#"{"model":"main","input":[{"n":123456789012345678901234567890}],"reasoning":{"summary":"auto","effort":"high"},"store":true,"provider":{"only":["x"],"zdr":false},"tools":[{"type":"function"}]}"#;
        for (review, level) in [("", ""), ("checker", "low"), ("main", "default")] {
            let out = prepare(raw, "openrouter", review, level, false, true, false).unwrap();
            assert!(out.contains("123456789012345678901234567890"));
            let body: Value = serde_json::from_str(&out).unwrap();
            assert_eq!(body["provider"], json!({"only":["x"],"zdr":true}));
            assert_eq!(body["store"], false);
            assert_eq!(body["reasoning"]["summary"], "auto");
            assert_eq!(
                body["model"],
                if review.is_empty() { "main" } else { review }
            );
            assert_eq!(
                body["tools"].as_array().unwrap().len(),
                if review.is_empty() { 3 } else { 1 }
            );
            assert_eq!(
                body["reasoning"]["effort"],
                match level {
                    "" => json!("high"),
                    "default" => Value::Null,
                    _ => json!("low"),
                }
            );
        }
    }
    #[test]
    fn search_forwards_only_its_command_envelope() {
        let raw = r#"{"id":"q","commands":{"a":"x"},"input":["secret"],"metadata":"secret","tools":"secret"}"#;
        let reply = prepare(raw, "openai", "", "", true, false, false).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&reply).unwrap(),
            json!({"id":"q","commands":{"a":"x"},"input":[]})
        );
        for raw in [
            "null",
            "[]",
            "{}",
            r#"{"commands":{}}"#,
            r#"{"commands":{"a":1}} {}"#,
        ] {
            assert!(prepare(raw, "openai", "", "", true, false, false).is_none());
        }
    }
}
