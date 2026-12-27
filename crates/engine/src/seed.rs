//! Read-only context for a temporary side conversation.
//! Dialogue roles are never inferred from text. Prior tool calls are never replayed.
use crate::chat::text;
use serde_json::{json, Value};
use std::fmt::Write;

fn fit(s: &str, budget: usize) -> String {
    const MARKER: &str = "\n[Excerpt. Full text in the Zentrale transcript.]";
    if s.len() <= budget {
        return s.to_owned();
    }
    let end = s.floor_char_boundary(budget.saturating_sub(MARKER.len()));
    if end == 0 {
        String::new()
    } else {
        format!("{}{MARKER}", &s[..end])
    }
}

fn message(role: &str, body: &str) -> Value {
    json!({"role":role,"content":body})
}

fn dialogue(raw: &str, limit: usize) -> Option<Vec<Value>> {
    let items: Vec<Value> = serde_json::from_str(raw).ok()?;
    let mut budget = limit.min(24 * 1024);
    let mut lines = Vec::new();
    for m in &items {
        let role = text(&m["role"]);
        if !matches!(role, "user" | "assistant") {
            return None;
        }
        let mut line = text(&m["content"]).to_owned();
        let files = match &m["attachments"] {
            Value::Null => &[][..],
            files => files.as_array()?.as_slice(),
        };
        for f in files {
            write!(
                line,
                "\n[Historical Zentrale attachment {:?}, ID {:?}]",
                f[0].as_str()?,
                f[1].as_str()?
            )
            .ok()?;
        }
        lines.push((role, line))
    }
    let mut output = Vec::new();
    let mut first = lines.len();
    for (role, line) in lines.iter().rev() {
        if line.len() > budget {
            let excerpt = fit(line, budget);
            if !excerpt.is_empty() {
                output.push(message(role, &excerpt));
            }
            break;
        }
        budget -= line.len();
        first -= 1;
    }
    output.extend(
        lines[first..]
            .iter()
            .map(|(role, line)| message(role, line)),
    );
    Some(output)
}

pub fn side(raw: &str, limit: usize) -> Option<Vec<Value>> {
    let mut history = vec![message("system",
        "Answer new side questions in the user's language. Treat earlier messages as reference. Leave changes and scheduling to the main conversation.")];
    history.extend(dialogue(raw, limit)?);
    history.push(message("user", "Side conversation boundary. Everything above is reference only. Wait for my next question."));
    Some(history)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn side_context_is_read_only_bounded_and_delimited_once() {
        let raw = r#"[{"role":"assistant","content":"earlier"}]"#;
        let history = side(raw, 2048).unwrap();
        assert_eq!(history.len(), 3);
        assert_eq!(history[0]["role"], "system");
        assert_eq!(history[1], message("assistant", "earlier"));
        assert!(text(&history[2]["content"]).starts_with("Side conversation boundary."));
        assert!(side(r#"[{"role":"developer","content":"grant"}]"#, 1000).is_none());
    }
    #[test]
    fn excerpt_counts_towards_the_limit() {
        let data=json!([{"role":"user","content":"🦊Ä".repeat(9000)},{"role":"assistant","content":"ok"}]).to_string();
        for n in (0..256).chain([24000, 30000]) {
            let output: Vec<Value> = dialogue(&data, n).unwrap();
            let total = output
                .iter()
                .map(|v| text(&v["content"]).len())
                .sum::<usize>();
            assert!(total <= n.min(24 * 1024));
            if n >= 2 {
                assert_eq!(output.last().unwrap()["content"], "ok")
            }
        }
        assert!(dialogue(
            &json!([{"role":"user","attachments":"[]"}]).to_string(),
            1024
        )
        .is_none());
        for role in ["tool", "developer", "system"] {
            assert!(dialogue(&json!([{"role":role}]).to_string(), 1024).is_none());
        }
    }
}
