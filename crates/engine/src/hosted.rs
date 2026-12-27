//! Public destinations and response boundaries for hosted inference.
use serde_json::{json, value::RawValue, Deserializer, Value};

pub fn slug(segment: &str) -> bool {
    (1..=100).contains(&segment.len())
        && segment.as_bytes()[0].is_ascii_alphanumeric()
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

fn route(path: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&path.split('/').count()) && path.split('/').all(slug)
}

fn dns_label(s: &str) -> bool {
    (1..=63).contains(&s.len())
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub fn space(address: &str, endpoint: &str) -> Result<Value, &'static str> {
    let raw = address.trim().to_ascii_lowercase();
    let url = raw.strip_suffix('/').unwrap_or(&raw);
    if !url
        .strip_prefix("https://")
        .and_then(|v| v.strip_suffix(".hf.space"))
        .is_some_and(dns_label)
    {
        return Err("use the HTTPS address of a Hugging Face Space ending in .hf.space");
    }
    let endpoint = endpoint.trim();
    let name = endpoint.strip_prefix('/').unwrap_or(endpoint);
    if !(1..=96).contains(&name.len())
        || name.starts_with('-')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err("enter a Gradio API endpoint name, such as predict");
    }
    Ok(json!({"url":url,"path":name}))
}

pub fn endpoint(kind: &str, address: &str) -> Result<Value, &'static str> {
    let url = address.trim().trim_end_matches('/');
    match kind {
        "replicate" | "fal" => {
            let official = crate::provider::profile(kind).unwrap().endpoint;
            if url != official && !(kind == "fal" && url == "https://queue.fal.run") {
                return Err("use the official hosted inference API URL");
            }
            Ok(json!({"url":official}))
        }
        "modal" => {
            if let Some(path) = url.strip_prefix("modal://") {
                if let [env, app, function] = path.split('/').collect::<Vec<_>>().as_slice() {
                    if [env, app, function].iter().all(|v| slug(v)) {
                        return Ok(
                            json!({"url":url,"environment":env,"app":app,"function":function}),
                        );
                    }
                }
                return Err(
                    "a Modal API connection requires an environment, App name and Function name",
                );
            }
            if let Some(web) = url.strip_prefix("https://") {
                let (host, path) = web.split_once('/').unwrap_or((web, ""));
                if host
                    .to_ascii_lowercase()
                    .strip_suffix(".modal.run")
                    .is_some_and(|s| s.split('.').all(dns_label))
                    && (path.is_empty() || route(path, 1, 8))
                {
                    return Ok(json!({"url":url}));
                }
            }
            Err("Modal provider URL must be a Modal HTTPS Web Function endpoint (.modal.run)")
        }
        _ => Err("unknown hosted inference provider"),
    }
}

// Validation and request construction share the same parse. Never accept a
// provider's response URL in place of a local path.
pub fn target(kind: &str, name: &str) -> Result<Value, &'static str> {
    match kind {
        "modal" if name.is_empty() => return Ok(json!({"path":""})),
        "fal" if route(name, 2, 8) => return Ok(json!({"path":format!("/{name}")})),
        "replicate" => {
            if let Some(deployment) = name.strip_prefix("deployment:") {
                if route(deployment, 2, 2) {
                    return Ok(json!({"path":format!("/deployments/{deployment}/predictions")}));
                }
            } else if let Some((model, version)) = name.split_once(':') {
                if route(model, 2, 2)
                    && version.len() == 64
                    && version
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
                {
                    return Ok(
                        json!({"path":"/predictions","verify":format!("/models/{model}/versions/{version}"),"version":version}),
                    );
                }
            } else if route(name, 2, 2) {
                return Ok(json!({"path":format!("/models/{name}/predictions")}));
            }
        }
        _ => (),
    }
    Err("invalid model target for the configured inference provider")
}

// Compare *decoded* strings. Keep numbers, ordering, duplicate keys and
// untouched string encodings byte-for-byte, even for large numeric IDs.
pub fn redact(mut input: &str, credential: &str, modal: bool) -> Option<String> {
    serde_json::from_str::<&RawValue>(input).ok()?;
    let parts = credential
        .split_once('.')
        .filter(|(id, secret)| modal && !id.is_empty() && !secret.is_empty());
    let mut out = String::with_capacity(input.len());
    while let Some(i) = input.find('"') {
        out.push_str(&input[..i]);
        input = &input[i..];
        let mut stream = Deserializer::from_str(input).into_iter::<String>();
        let mut value = stream.next()?.ok()?;
        let source = &input[..stream.byte_offset()];
        input = &input[source.len()..];
        let mut changed = false;
        for key in [Some(credential), parts.map(|p| p.0), parts.map(|p| p.1)]
            .into_iter()
            .flatten()
        {
            if !key.is_empty() && value.contains(key) {
                value = value.replace(key, "[redacted]");
                changed = true;
            }
        }
        if changed {
            out.push_str(&serde_json::to_string(&value).ok()?)
        } else {
            out.push_str(source)
        }
    }
    out.push_str(input);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_paths_and_account_destinations_are_distinct() {
        for name in [
            "org/..",
            "org/%2e%2e",
            "org/model?raw",
            "user/name/",
            "//bad/address",
            "org/model#token",
        ] {
            assert!(target("fal", name).is_err() && target("replicate", name).is_err());
        }
        assert_eq!(
            target("replicate", "deployment:team/model").unwrap()["path"],
            "/deployments/team/model/predictions"
        );
        assert_eq!(
            endpoint("fal", "https://queue.fal.run/").unwrap()["url"],
            "https://fal.run"
        );
        assert!(endpoint("modal", "https://user@org.modal.run").is_err());
        assert!(endpoint("modal", "https://org.modal.run:444").is_err());
        assert!(endpoint("modal", "modal://prod/worker/func").is_ok());
        assert_eq!(
            space("HTTPS://A-B.HF.SPACE/", "/predict").unwrap()["url"],
            "https://a-b.hf.space"
        );
    }

    #[test]
    fn escaped_echoes_are_filtered_after_decoding() {
        let src = r#" {"test\u0020key":"prefix test key","test":"quote: \"","large":1.234567890123456789e+50} "#;
        assert_eq!(
            redact(src, "test key", false).unwrap(),
            src.replace(r"test\u0020key", "[redacted]")
                .replace("test key", "[redacted]")
        );
        assert_eq!(redact(src, "", false).as_deref(), Some(src));
        assert!(redact("[] trailing", "test", false).is_none());
    }
}
