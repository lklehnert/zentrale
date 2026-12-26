//! Normalize one provider page at a time. Only an account response may
//! introduce a model ID. Discovery is not evidence of protected inference.
use crate::{
    chat::{list, text},
    effort::LEVELS,
    provider::{profile, Transport},
};
use serde_json::{json, Value};

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}

fn price(v: &Value) -> Option<f64> {
    let rate = number(v)? * 1e6;
    (0.0..=1e9).contains(&rate).then_some(rate)
}

fn has(values: &Value, v: &str) -> bool {
    list(values).iter().any(|e| e == v)
}

pub fn chat_models_query(kind: &str) -> &'static str {
    match kind {
        "redpill" => "?zdr=true",
        "venice" => "?type=text",
        _ => "",
    }
}

fn eligible(kind: &str, device: bool, id: &str, row: &Value) -> bool {
    let output = &row["architecture"]["output_modalities"];
    if id.is_empty()
        || row["lifecycle"] == "retired"
        || row["capabilities"]["completion_chat"] == false
        || (!list(output).is_empty() && !has(output, "text"))
    {
        return false;
    }
    match kind {
        "redpill" => {
            row["is_tee"] == true
                && has(&row["providers"], "phala")
                && has(&row["supported_endpoints"], "/v1/chat/completions")
                && has(&row["output_modalities"], "text")
        }
        "venice" => {
            let spec = &row["model_spec"];
            let caps = &spec["capabilities"];
            let encrypted = crate::provider::venice_encrypted(id);
            row["type"] == "text"
                && spec["offline"] != true
                && if encrypted {
                    has(&caps["e2eeProtocols"], "near-v4")
                } else {
                    caps["supportsE2EE"] != true
                }
        }
        "tinfoil" => has(&row["endpoints"], "/v1/chat/completions"),
        "chutes" => has(&row["output_modalities"], "text"),
        "nearai" => {
            row["owned_by"] == "nearai"
                && row["is_ready"] != false
                && has(&row["output_modalities"], "text")
                && !list(&row["supported_features"]).is_empty()
        }
        // The encrypted SDK pins one specific release.
        "lebrel" => id == "lebrel/deepseek-v4.1-flash-uncensored",
        "privatemode" => has(&row["tasks"], "generate"),
        "gemini" => has(&row["supportedGenerationMethods"], "generateContent"),
        "featherless" => row["available_on_current_plan"] != false,
        "openai" if device => row["visibility"] != "hidden" || id == "codex-auto-review",
        "openai" | "computecheap" => {
            let name = id.to_ascii_lowercase();
            (kind != "computecheap" || row["available"] != false)
                && ![
                    "embedding",
                    "whisper",
                    "tts",
                    "dall-e",
                    "sora",
                    "image",
                    "moderation",
                    "realtime",
                    "transcribe",
                    "audio",
                    "babbage",
                    "davinci",
                ]
                .iter()
                .any(|marker| name.contains(marker))
        }
        _ => true,
    }
}

fn model(kind: &str, device: bool, account: &str, row: &Value) -> Option<Value> {
    let (id, display) = match kind {
        "gemini" => {
            let name = text(&row["name"]);
            (
                name.strip_prefix("models/").unwrap_or(name),
                &row["displayName"],
            )
        }
        "openai" if device => (text(&row["slug"]), &row["display_name"]),
        "lebrel" => (text(&row["id"]), &row["lebrel"]["display_name"]),
        "venice" => (text(&row["id"]), &row["model_spec"]["name"]),
        _ => (text(&row["id"]), &row["name"]),
    };
    if !eligible(kind, device, id, row) {
        return None;
    }
    let mut name = [
        text(display),
        if kind == "lebrel" {
            text(&row["name"])
        } else {
            ""
        },
        text(&row["display_name"]),
        id,
    ]
    .into_iter()
    .find(|s| !s.is_empty())?
    .to_owned();
    if profile(kind).is_some_and(|p| p.transport != Transport::Direct) {
        let variant = format!("{id} {name}").to_lowercase();
        if (row["uncensored"] == true
            || variant.contains("abliterated")
            || variant.contains("uncensored"))
            && !name.to_lowercase().contains("uncensored")
        {
            name.push_str(" · Uncensored");
        }
    }
    let limit = [
        "context_length",
        "context_window",
        "max_context_length",
        "max_input_tokens",
        "inputTokenLimit",
    ]
    .into_iter()
    .filter_map(|field| number(&row[field]))
    .find(|v| *v >= 1. && *v < i64::MAX as f64)
    .map(|v| v as i64)
    .or_else(|| (kind == "lebrel").then_some(1048544));
    let mut result = json!({"id":id,"providerId":account,"name":name,
        "contextWindow":limit.unwrap_or(32000),"metadataEstimated":limit.is_none()});
    if kind == "commandcode" {
        let endpoint = ["/chat/completions", "/messages"]
            .into_iter()
            .find(|v| has(&row["supported_endpoints"], v))?;
        result["inferenceEndpoint"] = json!(endpoint);
    }
    let mut levels = Vec::new();
    for entry in list(&row["supported_reasoning_levels"]) {
        let level = text(&entry["effort"]);
        if LEVELS.contains(&level) && !levels.contains(&level) {
            levels.push(level)
        }
    }
    if kind == "privatemode" {
        for level in ["low", "medium", "high"] {
            if row["capabilities"]["effort"][level]["supported"] == true && !levels.contains(&level)
            {
                levels.push(level)
            }
        }
    }
    let advertised = match kind {
        "tinfoil" => &row["supported_efforts"],
        "venice" => &row["model_spec"]["capabilities"]["reasoningEffortOptions"],
        _ => &Value::Null,
    };
    for level in list(advertised).iter().filter_map(Value::as_str) {
        if LEVELS.contains(&level) && !levels.contains(&level) {
            levels.push(level);
        }
    }
    if !levels.is_empty() {
        result["reasoningLevels"] = json!(levels)
    }
    let rates = &row["pricing"];
    let money = |v| number(v).filter(|n| (0.0..=1e9).contains(n));
    let (input, output, cached) = match kind {
        "venice" => {
            let rates = &row["model_spec"]["pricing"];
            (
                money(&rates["input"]["usd"]),
                money(&rates["output"]["usd"]),
                money(&rates["cache_input"]["usd"]),
            )
        }
        "tinfoil" => (
            money(&rates["inputTokenPricePer1M"]),
            money(&rates["outputTokenPricePer1M"]),
            money(&rates["cachedInputTokenPricePer1M"]),
        ),
        "chutes" => (
            money(&rates["prompt"]),
            money(&rates["completion"]),
            money(&rates["input_cache_read"]),
        ),
        _ => (
            price(&rates["prompt"]),
            price(&rates["completion"]),
            price(&rates["input_cache_read"]),
        ),
    };
    if let (Some(input), Some(output)) = (input, output) {
        result["pricesKnown"] = Value::Bool(true);
        result["inputPrice"] = json!(input);
        result["outputPrice"] = json!(output);
        result["cachedPrice"] = json!(cached.unwrap_or(input));
    }
    Some(result)
}

pub fn page(kind: &str, auth: &str, account: &str, raw: &str, initial: bool) -> Option<String> {
    let device = kind == "openai" && auth == "device";
    if initial {
        let next = match kind {
            "redpill" => "/models?zdr=true",
            "venice" => "/models?type=text",
            "anthropic" => "/models?limit=1000",
            "featherless" => "/models?per_page=1000&page=1",
            _ if device => "/models?client_version=1.0.0",
            _ => "/models",
        };
        return Some(json!({"next":next}).to_string());
    }
    let data: Value = serde_json::from_str(raw).ok()?;
    let key = if device || kind == "gemini" {
        "models"
    } else {
        "data"
    };
    let rows = data[key].as_array()?;
    if rows.len() > 100_000 {
        return None;
    }
    let models: Vec<_> = rows
        .iter()
        .filter_map(|row| model(kind, device, account, row))
        .collect();
    // Only the query value comes from the response. The host escapes it
    // using the same URL library as the authenticated HTTP request.
    let mut next = "";
    let mut cursor = String::new();
    match kind {
        "anthropic" if data["has_more"] == true => {
            next = "/models?limit=1000&after_id=";
            cursor = text(&data["last_id"]).into();
        }
        "gemini" if !text(&data["nextPageToken"]).is_empty() => {
            next = "/models?pageToken=";
            cursor = text(&data["nextPageToken"]).into();
        }
        "featherless" if data["pagination"].is_object() => {
            let info = &data["pagination"];
            let current = number(&info["current_page"])?;
            let total = number(&info["total_pages"])?;
            if current > 0. && current < total {
                if current.fract() != 0. || current > u32::MAX as f64 {
                    return None;
                }
                next = "/models?per_page=1000&page=";
                cursor = (current as u64 + 1).to_string();
            }
        }
        _ => (),
    }
    if !next.is_empty() && (cursor.is_empty() || cursor.len() > 8192) {
        return None;
    }
    let mut result = json!({"next":next,"cursor":cursor});
    result["models"] = Value::Array(models);
    Some(result.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_supported_levels_and_text_are_exposed() {
        let row = json!({"id":"p","tasks":["generate"],"capabilities":{"effort":{"low":{"supported":true},"high":{"supported":true}}},"supported_reasoning_levels":[{"effort":"high"},{"effort":"alien"}]});
        let m = model("privatemode", false, "a", &row).unwrap();
        assert_eq!(m["reasoningLevels"], json!(["high", "low"]));
        assert_eq!(m["providerId"], "a");
        for bad in [
            Value::Null,
            json!(""),
            json!({"id":1}),
            json!({"id":"m","supported_features":[0],"owned_by":"nearai"}),
        ] {
            assert!(model("nearai", false, "account", &bad).is_none());
        }
    }
    #[test]
    fn chat_catalogs_use_per_million_prices_and_supported_endpoints() {
        let venice = json!({
            "id": "e2ee-venice",
            "type": "text",
            "model_spec": {
                "name": "Venice fixture",
                "pricing": {"input":{"usd":0.1},"output":{"usd":0.3},"cache_input":{"usd":0.02}},
                "capabilities": {
                    "e2eeProtocols": ["near-v4", "v1"],
                    "supportsE2EE": true,
                    "reasoningEffortOptions": ["low", "high", "unknown"]
                }
            },
        });
        let chutes = json!({
            "id": "chutes",
            "output_modalities": ["text"],
            "pricing": {"prompt": 0.1, "completion": 0.3, "input_cache_read": 0.02}
        });
        let tinfoil = json!({
            "id": "tinfoil",
            "endpoints": ["/v1/chat/completions"],
            "pricing": {"inputTokenPricePer1M": 0.1, "outputTokenPricePer1M": 0.3, "cachedInputTokenPricePer1M": 0.02}
        });
        for (kind, row) in [
            ("venice", &venice),
            ("tinfoil", &tinfoil),
            ("chutes", &chutes),
        ] {
            let item = model(kind, false, "owner", row).unwrap();
            assert_eq!(item["inputPrice"], 0.1);
            assert_eq!(item["outputPrice"], 0.3);
            assert_eq!(item["cachedPrice"], 0.02);
        }
        let item = model("venice", false, "owner", &venice).unwrap();
        assert_eq!(item["name"], "Venice fixture");
        assert_eq!(item["reasoningLevels"], json!(["low", "high"]));
        let mut legacy = venice;
        legacy["model_spec"]["capabilities"]["e2eeProtocols"] = json!(["v1"]);
        assert!(model("venice", false, "owner", &legacy).is_none());
        let mut audio = tinfoil;
        audio["endpoints"] = json!(["/v1/audio/transcriptions"]);
        assert!(model("tinfoil", false, "owner", &audio).is_none());
    }

    #[test]
    fn reject_invalid_or_incomplete_pages() {
        for raw in [
            "",
            "[]",
            "{}",
            r#"{"data":[],"has_more":true}"#,
            r#"{"data":{"id":"m"}}"#,
        ] {
            assert!(page("anthropic", "api", "", raw, false).is_none());
        }
        let m = model(
            "openai",
            false,
            "a",
            &json!({"id":"m","pricing":{"prompt":"0","completion":"0"},"context_length":"Inf"}),
        )
        .unwrap();
        assert_eq!(m["pricesKnown"], true);
        assert_eq!(m["metadataEstimated"], true);
    }
}
