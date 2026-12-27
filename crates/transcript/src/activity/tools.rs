use super::*;
use std::collections::BTreeMap;
use std::sync::OnceLock;

type Names = BTreeMap<&'static str, [&'static str; 2]>;
fn labels() -> &'static Names {
    static LABELS: OnceLock<Names> = OnceLock::new();
    LABELS.get_or_init(|| {
        let aliases: Names = serde_json::from_str(include_str!("tools.json")).unwrap();
        aliases
            .into_iter()
            .flat_map(|(keys, pair)| keys.split_ascii_whitespace().map(move |k| (k, pair)))
            .collect()
    })
}

impl View {
    pub fn tool_label(&self, name: &str, input: &Value) -> String {
        let mut key = name;
        if let Some(("functions" | "multi_agent_v1" | "multi_agent_v2", tool)) = key.split_once('.')
        {
            key = tool
        }
        if let Some((server, tool)) = key
            .strip_prefix("mcp__")
            .and_then(|s| s.split_once("__").or_else(|| s.split_once('.')))
            && matches!(
                server,
                "fileshares" | "github" | "huggingface" | "ssh" | "workspace"
            )
        {
            key = tool;
        }
        if key == "write_stdin" && !input.is_null() {
            let args = decoded(input);
            if string(&args["chars"]).is_empty() && args["eof"] != true {
                key = "poll_stdin"
            }
        }
        if let Some(pair) = labels().get(key) {
            return pair[usize::from(self.english)].into();
        }
        let label = self.label("Werkzeug", "Tool");
        if name.is_empty() {
            label.into()
        } else {
            format!("{label} ({})", name.replace('_', " "))
        }
    }
}

/// A compact preview of the public arguments already shown in the tool details.
pub fn summary(name: &str, input: &Value) -> Option<String> {
    let args = decoded(input);
    let fields = if name == "deliver_file" {
        ["name", "path"].as_slice()
    } else {
        ["query", "command", "cmd", "path", "filename", "url"].as_slice()
    };
    let (field, value) = fields
        .iter()
        .filter_map(|&field| Some((field, args.get(field)?.as_str()?.trim())))
        .find(|(_, value)| !value.is_empty())?;
    let preview = if matches!(field, "command" | "cmd") {
        value.lines().next()?
    } else {
        value
    };
    let line = preview.split_whitespace().collect::<Vec<_>>().join(" ");
    let end = line
        .char_indices()
        .nth(180)
        .map_or(line.len(), |(end, _)| end);
    Some(if end < line.len() || preview.len() < value.len() {
        format!("{}…", &line[..end])
    } else {
        line
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_tool_names_work_for_old_and_new_receipts() {
        let mut view = View::default();
        for key in [
            "functions.exec_command",
            "mcp__workspace__run_code",
            "local_shell",
        ] {
            assert_eq!(view.tool_label(key, &Value::Null), "Befehl ausführen");
        }
        assert_eq!(
            view.tool_label("write_stdin", &json!("{}")),
            "Prozessausgabe abrufen"
        );
        assert_eq!(
            view.tool_label("write_stdin", &json!({"eof":true})),
            "Prozess fortsetzen"
        );
        view.english = true;
        assert_eq!(view.tool_label("read_file", &Value::Null), "Read file");
        assert_eq!(
            view.tool_label("custom_tool", &Value::Null),
            "Tool (custom tool)"
        );
    }

    #[test]
    fn preview_uses_public_argument_fields_and_fits_one_line() {
        assert_eq!(
            summary("web_search", &json!(r#"{"query":"Fedora\n   MicroVM"}"#)).as_deref(),
            Some("Fedora MicroVM")
        );
        assert_eq!(
            summary(
                "deliver_file",
                &json!({"name":"paper.pdf","content":"private text"})
            )
            .as_deref(),
            Some("paper.pdf")
        );
        assert!(summary("humanize_text", &json!({"texts":["private text"]})).is_none());
        assert!(summary("web_search", &json!("{malformed}")).is_none());
        assert_eq!(
            summary("run_shell", &json!({"command":"rg --files\nfind ."})).as_deref(),
            Some("rg --files…")
        );
        let clipped = summary("run_shell", &json!({"command":"ä".repeat(181)})).unwrap();
        assert_eq!(clipped, format!("{}…", "ä".repeat(180)));
    }
}
