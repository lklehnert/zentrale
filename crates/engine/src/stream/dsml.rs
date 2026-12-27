//! Convert DSML tool output from the text channel into validated call inputs.
use serde_json::Value;

const RAW_TOOL_PREFIX: &str = "<\u{ff5c}DSML\u{ff5c}";

pub fn raw_tool_text(text: &str) -> bool {
    raw_start(text, false).is_some()
}

pub fn visible_preview(text: &str) -> &str {
    &text[..raw_start(text, true).unwrap_or(text.len())]
}

/// Some compatible endpoints return the model's DSL in the text channel.
/// Extract complete top-level batches outside Markdown examples.
pub fn raw_calls(mut text: &str, limit: usize) -> Option<Vec<(String, String)>> {
    let mut calls = Vec::new();
    while let Some(index) = raw_start(text, false) {
        text = raw_batch(&text[index..], &mut calls, limit)?;
    }
    (!calls.is_empty()).then_some(calls)
}

fn raw_batch<'a>(
    mut input: &'a str,
    calls: &mut Vec<(String, String)>,
    limit: usize,
) -> Option<&'a str> {
    let (root, rest) = raw_tag(input, false)?;
    if !matches!(root, "calls" | "function_calls" | "tool_calls") {
        return None;
    }
    input = rest;
    let before = calls.len();
    loop {
        if let Some((tag, tail)) = raw_tag(input, true) {
            return (tag == root && calls.len() > before).then_some(tail);
        }
        if calls.len() >= limit {
            return None;
        }
        let (tag, rest) = raw_tag(input, false)?;
        let (name, tail) = raw_name(tag.strip_prefix("invoke ")?)?;
        if !tail.is_empty() {
            return None;
        }
        input = rest;
        let mut arguments = serde_json::Map::new();
        loop {
            if let Some(("invoke", rest)) = raw_tag(input, true) {
                input = rest;
                break;
            }
            let (tag, rest) = raw_tag(input, false)?;
            let (key, kind) = raw_name(tag.strip_prefix("parameter ")?)?;
            let end = "</\u{ff5c}DSML\u{ff5c}";
            let (body, after) = rest.split_once(end)?;
            let (tag, rest) = after.split_once('>')?;
            if tag.trim() != "parameter" || body.contains(RAW_TOOL_PREFIX) {
                return None;
            }
            let value = match kind {
                "string=\"true\"" => body.into(),
                "string=\"false\"" => serde_json::from_str(body).ok()?,
                _ => return None,
            };
            if arguments.insert(key.to_owned(), value).is_some() {
                return None;
            }
            input = rest;
        }
        calls.push((name.to_owned(), Value::Object(arguments).to_string()));
    }
}

fn raw_start(text: &str, partial: bool) -> Option<usize> {
    let mut fence = None;
    let mut inline = 0;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_start_matches(' ');
        let start = offset;
        offset += line.len();
        if let Some(marker @ (b'`' | b'~')) = body
            .as_bytes()
            .first()
            .copied()
            .filter(|_| line.len() - body.len() < 4)
        {
            let count = body.bytes().take_while(|c| *c == marker).count();
            if count >= 3 {
                if fence.is_none() {
                    fence = Some((marker, count));
                } else if fence.is_some_and(|(c, n)| c == marker && count >= n)
                    && body[count..].trim().is_empty()
                {
                    fence = None;
                }
                inline = 0;
                continue;
            }
        }
        if fence.is_some() || line.len() - body.len() >= 4 || body.starts_with(['>', '\t']) {
            continue;
        }
        let mut rest = body;
        while let Some(i) = rest.find(['<', '`']) {
            rest = &rest[i..];
            let pos = line.len() - rest.len();
            if rest.starts_with('`') {
                let count = rest.bytes().take_while(|c| *c == b'`').count();
                if inline == 0 || count == inline {
                    inline = if inline == 0 { count } else { 0 };
                }
                rest = &rest[count..];
                continue;
            }
            if inline == 0
                && !line[..pos].ends_with('\\')
                && (rest.starts_with(RAW_TOOL_PREFIX)
                    || partial && offset == text.len() && RAW_TOOL_PREFIX.starts_with(rest))
            {
                return Some(start + pos);
            }
            rest = &rest[1..];
        }
        if body.trim().is_empty() {
            inline = 0;
        }
    }
    None
}

fn raw_tag(input: &str, closing: bool) -> Option<(&str, &str)> {
    let input = input.trim_start();
    let tag = if closing {
        input.strip_prefix("</\u{ff5c}DSML\u{ff5c}")?
    } else {
        input.strip_prefix(RAW_TOOL_PREFIX)?
    };
    let (tag, rest) = tag.split_once('>')?;
    Some((tag.trim(), rest))
}

fn raw_name(input: &str) -> Option<(&str, &str)> {
    let (name, rest) = input
        .trim_start()
        .strip_prefix("name=\"")?
        .split_once('"')?;
    (!name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')))
    .then_some((name, rest.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn raw_tool_batches_can_be_mixed_with_prose_but_not_quoted_examples() {
        let batch = concat!(
            "<\u{ff5c}DSML\u{ff5c} calls>\n",
            "<\u{ff5c}DSML\u{ff5c} invoke name=\"run_shell\">\n",
            "<\u{ff5c}DSML\u{ff5c} parameter name=\"command\" string=\"true\">printf 'a&b' > test.txt",
            "</\u{ff5c}DSML\u{ff5c} parameter>\n",
            "</\u{ff5c}DSML\u{ff5c} invoke>\n",
            "</\u{ff5c}DSML\u{ff5c} calls>"
        );
        let response = format!("Ich erstelle eine Datei.\n{batch}\nWeiterer Text.\n{batch}");
        let calls = raw_calls(&response, 2).unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].0, "run_shell");
        assert_eq!(
            calls[0].1,
            json!({"command": "printf 'a&b' > test.txt"}).to_string()
        );
        assert!(raw_calls(&response, 1).is_none());
        assert!(raw_calls(&format!("{batch}\n{RAW_TOOL_PREFIX} calls>"), 5).is_none());
        assert!(!raw_tool_text(&format!("```xml\n{batch}\n```")));
        assert!(!raw_tool_text(&format!("Beispiel: `{batch}`")));
        assert!(!raw_tool_text(
            &batch
                .lines()
                .map(|line| format!("> {line}\n"))
                .collect::<String>()
        ));
        assert_eq!(visible_preview(&response), "Ich erstelle eine Datei.\n");
        assert_eq!(visible_preview("Text\n<\u{ff5c}DS"), "Text\n");
        assert_eq!(
            visible_preview("Text\n<normaler Text>"),
            "Text\n<normaler Text>"
        );
    }
}
