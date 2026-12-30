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

pub(super) fn tool_key(name: &str) -> &str {
    let key = match name.split_once('.') {
        Some(("functions" | "multi_agent_v1" | "multi_agent_v2", tool)) => tool,
        _ => name,
    };
    match key
        .strip_prefix("mcp__")
        .and_then(|s| s.split_once("__").or_else(|| s.split_once('.')))
    {
        Some(("fileshares" | "github" | "huggingface" | "ssh" | "workspace", tool)) => tool,
        _ => key,
    }
}

impl View {
    pub fn tool_label(&self, name: &str, input: &Value) -> String {
        let mut key = tool_key(name);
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

    /// Compact metadata from the activity receipt, also when expanded details are closed.
    pub fn tool_summary(&self, name: &str, input: &Value, content: &Value) -> Option<String> {
        let args = decoded(input);
        let key = tool_key(name);
        self.argument_summary(key, &args).or_else(|| {
            let count = decoded(content)["count"].as_u64()?;
            self.result_count(key, count)
        })
    }

    pub(super) fn result_count(&self, key: &str, count: u64) -> Option<String> {
        let (singular, plural) = match key {
            "share_list" => (
                self.label("Freigabe", "share"),
                self.label("Freigaben", "shares"),
            ),
            "share_directory" => (
                self.label("Eintrag", "entry"),
                self.label("Einträge", "entries"),
            ),
            "share_search" | "websearch" | "web_search" | "web.run" => (
                self.label("Treffer", "result"),
                self.label("Treffer", "results"),
            ),
            _ => return None,
        };
        Some(format!(
            "{count} {}",
            if count == 1 { singular } else { plural }
        ))
    }

    fn argument_summary(&self, name: &str, args: &Value) -> Option<String> {
        if name == "humanize_text"
            || name.ends_with(".humanize_text")
            || name.ends_with("__humanize_text")
        {
            return self.passage_label(args);
        }
        let tool = string(&args["tool"]).trim();
        if name == "mcp_call" && !tool.is_empty() && tool_key(tool) != "mcp_call" {
            return self
                .argument_summary(tool_key(tool), &decoded(&args["arguments"]))
                .or_else(|| Some(one_line(tool, false)));
        }
        let fields: &[&str] = match name {
            "deliver_file" | "share_download" => &["name", "path", "filename"],
            "share_directory" if args["path"] == "" => {
                return Some(self.label("Stammverzeichnis", "Root directory").into());
            }
            "packages_install" if let Some(packages) = item_summary(&args["packages"]) => {
                return Some(packages);
            }
            "repository" | "github" | "read_repository" | "write_repository" | "clone_source" => {
                &["repo", "repository", "repo_id", "repoId", "url", "source"]
            }
            "source_git" | "ssh_git" => &["command", "cmd", "repo", "repository", "source"],
            "huggingface_files"
            | "huggingface_dataset_files"
            | "huggingface_download"
            | "huggingface_dataset_download"
            | "huggingface_dataset_publish" => &[
                "dataset",
                "dataset_id",
                "datasetId",
                "repo_id",
                "repoId",
                "name",
                "path",
            ],
            "run_hosted_model" | "review" => &["model", "modelId", "tool"],
            "write_stdin" | "poll_stdin" if args["eof"] == true => return Some("EOF".into()),
            "write_stdin" | "poll_stdin" | "job_poll" | "job_status" | "job_logs" | "job_wait"
            | "job_stop" => {
                return ["session_id", "sessionId", "jobId", "id"]
                    .into_iter()
                    .find_map(|field| {
                        let value = &args[field];
                        value
                            .as_str()
                            .filter(|s| !s.trim().is_empty())
                            .map(|s| one_line(s.trim(), false))
                            .or_else(|| value.as_u64().map(|id| id.to_string()))
                    });
            }
            "machine_select" | "machine_properties" => &["name", "machine", "target", "host"],
            "web_search" | "share_search" if args["queries"].is_array() => {
                return item_summary(&args["queries"]);
            }
            "web_fetch" if args["urls"].is_array() => return item_summary(&args["urls"]),
            "share_read" if args["paths"].is_array() => return item_summary(&args["paths"]),
            "run_shell" if args["commands"].is_array() => return item_summary(&args["commands"]),
            _ => &[],
        };
        fields
            .iter()
            .copied()
            .chain([
                "query",
                "command",
                "cmd",
                "path",
                "file_path",
                "filePath",
                "filename",
                "url",
                "directory",
                "pattern",
                "tool",
                "name",
                "title",
            ])
            .find_map(|field| {
                let value = args.get(field)?.as_str()?.trim();
                (!value.is_empty()).then(|| one_line(value, matches!(field, "command" | "cmd")))
            })
    }
}

fn item_summary(items: &Value) -> Option<String> {
    let mut items = list(items)
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut line = items.by_ref().take(4).collect::<Vec<_>>().join(", ");
    if items.next().is_some() {
        line.push_str(", …");
    }
    (!line.is_empty()).then(|| one_line(&line, false))
}

fn one_line(value: &str, first_line: bool) -> String {
    let preview = if first_line {
        value.lines().next().unwrap_or_default()
    } else {
        value
    };
    let line = preview.split_whitespace().collect::<Vec<_>>().join(" ");
    let end = line
        .char_indices()
        .nth(180)
        .map_or(line.len(), |(end, _)| end);
    if end < line.len() || preview.len() < value.len() {
        format!("{}…", &line[..end])
    } else {
        line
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
            "Tool (custom tool)"
        );
    }

    #[test]
    fn preview_uses_public_argument_fields_and_fits_one_line() {
        let view = View::default();
        let summary = |name: &str, args: &Value| view.tool_summary(name, args, &Value::Null);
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
        assert!(summary("web_search", &json!("{malformed}")).is_none());
        assert_eq!(
            summary("run_shell", &json!({"command":"rg --files\nfind ."})).as_deref(),
            Some("rg --files…")
        );
        let clipped = summary("run_shell", &json!({"command":"ä".repeat(181)})).unwrap();
        assert_eq!(clipped, format!("{}…", "ä".repeat(180)));
    }

    #[test]
    fn preview_shows_share_and_tool_metadata_without_payloads() {
        let view = View::default();
        for (name, args, content, expected) in [
            (
                "share_search",
                json!(r#"{"shareId":"share","query":"Auftrag Köln"}"#),
                json!({"count":0}),
                Some("Auftrag Köln"),
            ),
            (
                "share_search",
                json!({"shareId":"share"}),
                json!("completed"),
                None,
            ),
            (
                "share_list",
                json!({}),
                json!({"count":0}),
                Some("0 Freigaben"),
            ),
            (
                "share_directory",
                json!({"path":""}),
                json!({"count":3}),
                Some("Stammverzeichnis"),
            ),
            (
                "share_read",
                json!({"path":"plan/auftrag.pdf"}),
                Value::Null,
                Some("plan/auftrag.pdf"),
            ),
            (
                "functions.packages_install",
                json!({"packages":["uv","openpyxl","pip","pandas","polars"]}),
                Value::Null,
                Some("uv, openpyxl, pip, pandas, …"),
            ),
            (
                "write_stdin",
                json!({"session_id":42,"chars":"sensitive"}),
                Value::Null,
                Some("42"),
            ),
            (
                "read_repository",
                json!({"repository":"team/docs"}),
                Value::Null,
                Some("team/docs"),
            ),
            (
                "mcp_call",
                json!({"tool":"mcp__workspace__read_file","arguments":"{\"file_path\":\"plan.md\"}"}),
                Value::Null,
                Some("plan.md"),
            ),
            (
                "humanize_text",
                json!({"texts":["private text"]}),
                Value::Null,
                Some("Ein Textabschnitt"),
            ),
            (
                "write_stdin",
                json!({"chars":"sensitive"}),
                Value::Null,
                None,
            ),
        ] {
            assert_eq!(
                view.tool_summary(name, &args, &content).as_deref(),
                expected,
                "{name}"
            );
        }
        let english = View {
            english: true,
            ..view
        };
        assert_eq!(
            english
                .tool_summary("share_list", &Value::Null, &json!({"count":1}))
                .as_deref(),
            Some("1 share")
        );
    }
}
