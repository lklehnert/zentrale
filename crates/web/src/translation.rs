//! Only fixed interface labels are translation keys. Never look up user
//! text, provider names or other external data as interface strings.
use std::{collections::HashMap, sync::LazyLock};

static ENGLISH: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("locale/en.json")).expect("English messages")
});

pub fn german_error(message: &str) -> &str {
    static ERRORS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("locale/de-errors.json")).expect("German diagnostics")
    });
    ERRORS.get(message).map(String::as_str).unwrap_or(message)
}

pub fn english(key: &'static str) -> &'static str {
    lookup(key).unwrap_or(key)
}

pub fn lookup(key: &str) -> Option<&'static str> {
    ENGLISH.get(key).map(String::as_str)
}

// Insert each argument once. Braces inside a model or tool value are data.
pub fn fill(template: &str, values: &[&dyn std::fmt::Display]) -> String {
    use std::fmt::Write;
    let mut parts = template.split("{}");
    let mut result = parts.next().unwrap_or_default().to_owned();
    for (value, literal) in values.iter().zip(parts) {
        write!(result, "{value}{literal}").unwrap();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translations_preserve_fallback_and_substitutions() {
        assert_eq!(english("Unterhaltungen"), "Conversations");
        assert_eq!(english("unknown"), "unknown");
        assert_eq!(german_error("Paused by the user"), "Vom Nutzer pausiert");
        assert_eq!(fill("{} · {}", &[&"A {} B", &42]), "A {} B · 42");
        for (key, value) in ENGLISH.iter() {
            assert_eq!(
                key.matches("{}").count(),
                value.matches("{}").count(),
                "{key}"
            );
            assert!(!value.trim().is_empty(), "{key}");
            for part in key.split('{').skip(1) {
                if let Some((name, _)) = part.split_once('}')
                    && name.chars().all(|c| c.is_ascii_alphanumeric())
                {
                    assert!(value.contains(&format!("{{{name}}}")), "{key} -> {value}");
                }
            }
        }
    }
}
