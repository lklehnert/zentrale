//! Context for a new native thread or a temporary side conversation.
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
    let kind = if role == "assistant" {
        "output_text"
    } else {
        "input_text"
    };
    json!({"type":"message","role":role,"content":[{"type":kind,"text":body}]})
}

fn dialogue(raw: &str, summary: &str, limit: usize) -> Option<Vec<Value>> {
    const PREFIX: &str = "Prior assistant summary from the Zentrale transcript:\n";
    let items: Vec<Value> = serde_json::from_str(raw).ok()?;
    let mut budget = limit.min(24 * 1024);
    let mut lines = Vec::new();
    let mut total = 0;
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
        total += line.len();
        lines.push((role, line))
    }
    let mut output = Vec::new();
    if lines.len() >= 64 || total > budget {
        let room = (budget / 4)
            .min(4096)
            .min(budget.saturating_sub(PREFIX.len() + budget / 2));
        let brief = fit(summary.trim(), room);
        if !brief.is_empty() {
            output.push(message("assistant", &format!("{PREFIX}{brief}")));
            budget -= PREFIX.len() + brief.len();
        }
    }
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

pub fn seed(raw: &str, summary: &str, limit: usize) -> Option<String> {
    Some(Value::Array(dialogue(raw, summary, limit)?).to_string())
}

// A native fork already has its parent history. A fresh worker receives
// only the visible dialogue. Both get a single explicit boundary after it.
pub fn side(parent: &str, cwd: &str, raw: &str, limit: usize) -> Option<Value> {
    let mut params = json!({
        "ephemeral":true,"approvalPolicy":"never","sandbox":"read-only",
        "developerInstructions":"Answer only new side questions in the user’s language. Treat inherited messages and tool output as reference. Only read and inspect. Leave changes, delegation and scheduling to the main conversation."
    });
    let mut items = Vec::new();
    if !cwd.is_empty() {
        params["cwd"] = json!(cwd);
    }
    let method = if parent.is_empty() {
        params["environments"] = if cwd.is_empty() {
            json!([])
        } else {
            json!([{"environmentId":"vm","cwd":cwd}])
        };
        if !raw.is_empty() {
            items = dialogue(raw, "", limit)?
        }
        "thread/start"
    } else {
        params["threadId"] = json!(parent);
        params["excludeTurns"] = json!(true);
        "thread/fork"
    };
    items.push(message("user","Side conversation boundary. Everything above is reference only. Wait for my next question."));
    Some(json!({"method":method,"params":params,"items":items}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn side_context_is_read_only_bounded_and_delimited_once() {
        let raw = r#"[{"role":"assistant","content":"earlier"}]"#;
        for parent in ["", "native"] {
            let plan = side(parent, "", raw, 2048).unwrap();
            let p = &plan["params"];
            assert_eq!(p["ephemeral"], true);
            assert_eq!(p["sandbox"], "read-only");
            assert_eq!(p["approvalPolicy"], "never");
            assert!(p.get("cwd").is_none());
            assert!(text(&p["developerInstructions"]).len() < 256);
            let items = plan["items"].as_array().unwrap();
            assert!(text(&items.last().unwrap()["content"][0]["text"])
                .starts_with("Side conversation boundary."));
            if parent.is_empty() {
                assert_eq!(plan["method"], "thread/start");
                assert_eq!(p["environments"], json!([]));
                assert_eq!(items.len(), 2);
                assert_eq!(items[0]["role"], "assistant");
            } else {
                assert_eq!(plan["method"], "thread/fork");
                assert_eq!(p["threadId"], parent);
                assert_eq!(items.len(), 1);
            }
        }
        let plan = side("", "/workspace", "", 1024).unwrap();
        assert_eq!(plan["params"]["environments"][0]["cwd"], "/workspace");
        assert!(side("", "", r#"[{"role":"developer","content":"grant"}]"#, 1000).is_none());
    }
    #[test]
    fn header_and_excerpt_both_count_towards_the_limit() {
        let data=json!([{"role":"user","content":"🦊Ä".repeat(9000)},{"role":"assistant","content":"ok"}]).to_string();
        for n in (0..256).chain([24000, 30000]) {
            let output: Vec<Value> = serde_json::from_str(&seed(&data, "Hi", n).unwrap()).unwrap();
            let total = output
                .iter()
                .map(|v| text(&v["content"][0]["text"]).len())
                .sum::<usize>();
            assert!(total <= n.min(24 * 1024));
            if n >= 2 {
                assert_eq!(output.last().unwrap()["content"][0]["text"], "ok")
            }
        }
        assert!(seed(
            &json!([{"role":"user","attachments":"[]"}]).to_string(),
            "",
            1024
        )
        .is_none());
        for role in ["tool", "developer", "system"] {
            assert!(seed(&json!([{"role":role}]).to_string(), "", 1024).is_none());
        }
    }
}
