//! The catalog is authoritative. When it lacks effort information, keep
//! explicit user choices and use conservative defaults for unknown models.
pub const LEVELS: [&str; 5] = ["minimal", "low", "medium", "high", "xhigh"];

pub fn inferred(kind: &str, model: &str) -> &'static str {
    let name = model.to_ascii_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|p| name.contains(p));
    if name.contains("gpt-5") && has(&["5.1-codex-max", "5.2", "5.3", "5.4"]) {
        "low medium high xhigh"
    } else if has(&["gpt-5", "o1", "o3", "o4", "gemini-2.5"])
        || name.contains("claude") && has(&["3-7", "3.7", "sonnet-4", "opus-4", "haiku-4"])
        || kind == "openrouter" && has(&["deepseek-r", "qwen3", "qwq"])
    {
        "low medium high"
    } else if name.contains("gemini-3") {
        if name.contains("flash") {
            "minimal low medium high"
        } else {
            "low high"
        }
    } else {
        ""
    }
}

pub fn resolve(
    kind: &str,
    model: &str,
    declared: &str,
    requested: &str,
    reviewer: bool,
) -> &'static str {
    let levels = if declared.is_empty() {
        inferred(kind, model)
    } else {
        declared
    };
    let want = match requested {
        "" if reviewer => "low",
        "regular" => "medium",
        "" if !levels.is_empty() => "xhigh",
        "default" if !levels.is_empty() => "medium",
        other => other,
    };
    if levels.is_empty() {
        return LEVELS
            .into_iter()
            .find(|&level| level == want)
            .unwrap_or("default");
    }
    // Providers may return display order, so rank by effort, independent of order.
    let mut available = LEVELS
        .into_iter()
        .filter(|level| levels.split_ascii_whitespace().any(|s| s == *level));
    if let Some(exact) = available.clone().find(|&s| s == want) {
        return exact;
    }
    if matches!(want, "high" | "xhigh") {
        available.next_back()
    } else {
        available.next()
    }
    .unwrap_or("default")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reviewer_follows_the_model_at_low_effort() {
        assert_eq!(resolve("openai", "gpt-5.4", "", "", true), "low");
        assert_eq!(resolve("openai", "gpt-5.4", "", "", false), "xhigh");
        assert_eq!(
            resolve("openai", "gpt-5.4", "high minimal", "", true),
            "minimal"
        );
        assert_eq!(
            resolve("openai", "alias", "high low", "medium", false),
            "low"
        );
        assert_eq!(
            resolve("openai", "alias", "high low", "xhigh", false),
            "high"
        );
        assert_eq!(resolve("litellm", "alias", "", "minimal", false), "minimal");
        assert_eq!(resolve("litellm", "alias", "", "", false), "default");
    }
}
