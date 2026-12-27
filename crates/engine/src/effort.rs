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

// An explicit effort takes precedence over a release's initial value.
// A reviewer has its own low default regardless of the main model's effort.
pub fn select(
    kind: &str,
    model: &str,
    levels: &str,
    requested: &str,
    initial: Option<&str>,
    reviewer: bool,
) -> Result<&'static str, &'static str> {
    let explicit = !matches!(requested, "" | "default" | "regular");
    if explicit && !LEVELS.contains(&requested) {
        return Err("unsupported reasoning level");
    }
    let want = if requested.is_empty() && !reviewer {
        initial.unwrap_or_default()
    } else {
        requested
    };
    let value = resolve(kind, model, levels, want, reviewer);
    if explicit && initial.is_some() && value != requested {
        return Err("the model does not support this thinking level");
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn efforts_are_choices_not_grants() {
        let pick = |requested, reviewer| {
            select(
                "custom",
                "chat",
                "low high",
                requested,
                Some("high"),
                reviewer,
            )
        };
        assert_eq!(pick("", false), Ok("high"));
        assert_eq!(pick("", true), Ok("low"));
        assert_eq!(pick("low", false), Ok("low"));
        assert_eq!(pick("high", true), Ok("high"));
        assert!(pick("medium", false).is_err());
        assert!(pick("unknown", false).is_err());
        assert_eq!(
            select("custom", "chat", "low", "", Some("high"), false),
            Ok("low")
        );
    }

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
