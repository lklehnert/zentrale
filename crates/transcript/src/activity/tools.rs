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
            format!("{label} · {}", name.replace('_', " "))
        }
    }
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
            "Tool · custom tool"
        );
    }
}
