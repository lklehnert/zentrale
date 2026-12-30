use super::{tools::tool_key, *};

impl View {
    pub(super) fn request(&self, out: &mut Parts, name: &str, v: &Value, meta: &Value) {
        // Older providers wrapped calls, and sometimes serialized the inner
        // arguments a second time. Never fall back to their raw source text.
        let inner = match name {
            "harness" | "inspect" => string(&v["action"]),
            "mcp_call" => string(&v["tool"]),
            _ => "",
        };
        let humanizer = |s: &str| {
            s == "humanize_text" || s.ends_with(".humanize_text") || s.ends_with("__humanize_text")
        };
        if humanizer(name) || humanizer(inner) {
            let input = if humanizer(name) {
                Cow::Borrowed(v)
            } else {
                decoded(&v["arguments"])
            };
            if let Some(label) = self.passage_label(&input) {
                out.push(Note(label));
            }
            return;
        }
        let why = string(&meta["justification"]);
        let network = &meta["network"];
        match tool_key(name) {
            "web_search" | "share_search" if v["queries"].is_array() => {
                self.target(out, v, meta, "queries", Text);
            }
            "web_search" | "websearch" | "web.run" | "share_search" => {
                self.target(out, v, meta, "query", Text);
            }
            "web_fetch" if v["urls"].is_array() => self.target(out, v, meta, "urls", Text),
            "web_fetch" => self.target(out, v, meta, "url", Text),
            "share_read" if v["paths"].is_array() => self.target(out, v, meta, "paths", Path),
            "share_directory" | "share_read" => self.target(out, v, meta, "path", Path),
            "run_shell" if v["commands"].is_array() => {
                for command in list(&v["commands"]).iter().filter_map(Value::as_str) {
                    out.push(code(command, self.label("Befehl", "Command"), "sh"));
                }
            }
            "share_download" => self.target(out, v, meta, "name", Path),
            "share_list" => {
                if self.diagnostics && network.is_boolean() {
                    self.fields(out, &json!({"network":network}), &[], 0);
                }
            }
            "tool_search" | "job_stop" => {
                if name == "job_stop" {
                    out.push(Fields(vec![(
                        "Job".into(),
                        vec![Mono(string(&v["id"]).into())],
                    )]))
                } else {
                    self.fields(out, &json!({"query":v["query"]}), &[], 0)
                }
                if !why.is_empty() {
                    out.push(Note(why.into()))
                }
            }
            "get_goal" | "update_goal" | "create_goal" => self.goal(out, v, false),
            "write_stdin" => {
                let chars = string(&v["chars"])
                    .replace('\u{3}', "[Ctrl+C]")
                    .replace('\u{4}', "[Ctrl+D]")
                    .replace('\u{1b}', "[Esc]");
                if !chars.is_empty() {
                    out.push(code(
                        &chars,
                        self.label("Prozesseingabe", "Process input"),
                        "wrap",
                    ))
                }
                if v["eof"] == true {
                    out.push(Note(
                        self.label("Eingabe beenden (EOF)", "End input (EOF)")
                            .into(),
                    ))
                } else if chars.is_empty() {
                    out.push(Note(
                        self.label("Neue Prozessausgabe abrufen", "Fetch new process output")
                            .into(),
                    ))
                }
                if self.diagnostics {
                    self.fields(out, v, &["chars", "eof"], 0)
                }
            }
            _ => {
                let mcp = name.starts_with("mcp_");
                if self.diagnostics && !why.is_empty() {
                    out.push(Note(why.into()))
                }
                if let Some(cmd) = v["command"].as_str().or_else(|| v["cmd"].as_str()) {
                    out.push(code(cmd, self.label("Befehl", "Command"), "sh"))
                }
                if mcp {
                    if let Some(url) = v["url"].as_str() {
                        out.push(Mono(url.into()))
                    }
                    if name == "mcp_call" {
                        self.fields(out, &v["arguments"], &[], 0)
                    }
                    if self.diagnostics {
                        self.fields(
                            out,
                            v,
                            &["command", "cmd", "url", "arguments", "network"],
                            0,
                        )
                    }
                } else {
                    if let Some(body) = v["code"].as_str() {
                        out.push(if name == "code_mode" {
                            code(body, "JavaScript", "js")
                        } else {
                            code(body, "Python", "python")
                        })
                    }
                    if name == "apply_patch"
                        && let Some(patch) = v["input"].as_str()
                        && (self.diagnostics || meta["hasChanges"] != true)
                    {
                        out.push(code(patch, "Patch", "patch"))
                    }
                    if self.diagnostics {
                        let mut omit = vec!["command", "cmd", "code", "content"];
                        if network.is_boolean() {
                            omit.push("network")
                        }
                        if name == "packages_install" {
                            omit.push("packages")
                        }
                        if name == "apply_patch" {
                            omit.push("input")
                        }
                        self.fields(out, v, &omit, 0);
                    }
                }
                if network.is_boolean() && self.diagnostics {
                    self.fields(out, &json!({"network":network}), &[], 0);
                }
                if name == "packages_install" && v["packages"].is_array() {
                    self.fields(out, &json!({"packages":v["packages"]}), &[], 0)
                }
                if let Some(body) = v["content"].as_str() {
                    out.push(code(
                        body,
                        v["path"]
                            .as_str()
                            .unwrap_or(self.label("Inhalt", "Content")),
                        "",
                    ))
                }
                if let Some(s) = v.as_str() {
                    if s.trim_start().starts_with(['[', '{']) {
                        out.push(Note(
                            self.label(
                                "Die Parameter konnten nicht gelesen werden.",
                                "Could not read the parameters.",
                            )
                            .into(),
                        ))
                    } else if !s.is_empty() {
                        out.push(Text(s.into()))
                    }
                } else if self.diagnostics
                    && object(v).next().is_none()
                    && why.is_empty()
                    && network.is_null()
                {
                    out.push(Note(
                        self.label("Keine Parameter erforderlich.", "No parameters required.")
                            .into(),
                    ))
                }
            }
        }
    }

    fn target(
        &self,
        out: &mut Parts,
        input: &Value,
        meta: &Value,
        field: &str,
        part: fn(String) -> Part,
    ) {
        if let Some(value) = input[field].as_str().filter(|s| !s.is_empty()) {
            out.push(part(value.into()));
        }
        for value in list(&input[field]).iter().filter_map(Value::as_str) {
            out.push(part(value.into()));
        }
        if self.diagnostics {
            self.fields(out, input, &[field], 0);
            if meta["network"].is_boolean() {
                self.fields(out, &json!({"network":meta["network"]}), &[], 0);
            }
        }
    }

    pub(super) fn passage_label(&self, input: &Value) -> Option<String> {
        let count = input["passages"].as_u64().unwrap_or_else(|| {
            list(&input["texts"]).len() as u64 + u64::from(!string(&input["text"]).is_empty())
        });
        match count {
            0 => None,
            1 => Some(self.label("Ein Textabschnitt", "One passage").into()),
            _ => Some(format!(
                "{count} {}",
                self.label("Textabschnitte", "passages")
            )),
        }
    }
}
