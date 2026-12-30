use super::{tools::tool_key, *};

impl View {
    pub(super) fn result(&self, out: &mut Parts, name: &str, v: &Value, failed: bool) {
        let name = tool_key(name);
        match name {
            "github" => self.github(out, v),
            "share_read" | "run_shell"
                if let (Some(count), Some(requested)) =
                    (v["count"].as_u64(), v["requested"].as_u64()) =>
            {
                let label = if name == "share_read" {
                    self.label("Dateien gelesen", "files read")
                } else {
                    self.label("Befehle erfolgreich", "commands succeeded")
                };
                out.push(Note(format!("{count}/{requested} {label}")));
            }
            "web_fetch" if v.is_object() && !failed => {
                if let (Some(count), Some(requested)) =
                    (v["count"].as_u64(), v["requested"].as_u64())
                {
                    out.push(Note(format!(
                        "{count}/{requested} {}",
                        self.label("Seiten abgerufen", "pages retrieved")
                    )));
                }
                let title = string(&v["title"]);
                if !title.is_empty() {
                    out.push(Note(title.into()));
                }
                if v["truncated"] == true {
                    out.push(Note(
                        self.label("Gekürzter Seitentext", "Page text shortened")
                            .into(),
                    ));
                }
            }
            "web_search" | "websearch" | "web.run" if v.is_object() && !failed => {
                let items = list(&v["results"]);
                let count = v["count"]
                    .as_u64()
                    .or_else(|| v["results"].is_array().then_some(items.len() as u64));
                let provider = match string(&v["provider"]) {
                    "parallel" => "Parallel",
                    "brave" => "Brave",
                    "tinfoil" => "Tinfoil",
                    "duckduckgo" => "DuckDuckGo",
                    other => other,
                };
                let count = count.and_then(|count| self.result_count(name, count));
                let summary = count
                    .as_deref()
                    .into_iter()
                    .chain((!provider.is_empty()).then_some(provider))
                    .collect::<Vec<_>>()
                    .join(", ");
                if !summary.is_empty() {
                    out.push(Note(summary));
                }
                if let Some(count) = v["prefetched"].as_u64().filter(|&count| count > 0) {
                    out.push(Note(format!(
                        "{count} {}",
                        self.label("vorab abgerufen", "prefetched")
                    )));
                }
                if self.diagnostics {
                    self.fields(out, v, &["provider", "count", "results"], 0);
                }
                if items.is_empty() {
                    return;
                }
                out.push(List {
                    label: self.label("Suchergebnisse", "Search results").into(),
                    page: 20,
                    items: items
                        .iter()
                        .map(|row| {
                            let mut parts = vec![Link(
                                string(&row["url"]).into(),
                                string(&row["title"]).into(),
                            )];
                            if let Some(s) = row["snippet"].as_str() {
                                parts.push(Note(s.into()))
                            }
                            parts
                        })
                        .collect(),
                })
            }
            "share_list" | "share_directory" | "share_search"
                if let Some(count) = v["count"].as_u64() =>
            {
                if let Some(label) = self.result_count(name, count) {
                    out.push(Note(label));
                }
            }
            _ if matches!(string(v), "completed" | "delivered") => (),
            "tool_search" if v.is_array() => {
                let items = list(v)
                    .iter()
                    .map(|item| {
                        if let Some((name, rest)) = string(item).split_once(char::is_whitespace)
                            && rest.trim_start().starts_with('{')
                            && let Some(i) = rest.rfind('}')
                        {
                            let mut row = vec![Tool(name.into()), Mono(name.into())];
                            let desc = rest[i + 1..].trim();
                            if !desc.is_empty() {
                                row.push(Note(desc.into()))
                            }
                            row.push(Details(
                                self.label("Parameter", "Parameters").into(),
                                rest[..=i].trim().into(),
                            ));
                            row
                        } else {
                            self.value(item, "", 0)
                        }
                    })
                    .collect();
                out.push(List {
                    label: self.label("Gefundene Werkzeuge", "Discovered tools").into(),
                    page: 20,
                    items,
                });
            }
            "job_stop" if *v == true => out.push(Note(
                self.label("Stopp angefordert.", "Stop requested.").into(),
            )),
            "get_goal" | "create_goal" | "update_goal" => self.goal(out, v, true),
            "update_plan" if v["plan"].is_array() => {
                let items = list(&v["plan"])
                    .iter()
                    .enumerate()
                    .map(|(i, step)| {
                        vec![
                            Text(format!("{}. {}", i + 1, string(&step["step"]))),
                            self.status(string(&step["status"])),
                        ]
                    })
                    .collect();
                out.push(List {
                    label: self.label("Arbeitsplan", "Work plan").into(),
                    items,
                    page: 20,
                });
            }
            "apply_patch" if !self.diagnostics => (),
            _ if name.starts_with("mcp_") => self.mcp(out, name, v),
            _ if v["job"].is_object()
                || v["output"].is_string()
                || v["exitCode"].is_number()
                || v["truncated"] == true =>
            {
                self.job(out, name, v)
            }
            _ if v["entries"].is_array()
                || (name == "read_file" && v["content"].is_string())
                || v["written"] == true
                || v["saved"] == true
                || v["deleted"] == true =>
            {
                self.file(out, v)
            }
            _ if v.is_boolean() => {
                if *v == false {
                    out.push(Note(
                        self.label("Aktion nicht ausgeführt.", "Action not performed.")
                            .into(),
                    ))
                } else if self.diagnostics {
                    out.push(Note(
                        self.label("Aktion abgeschlossen.", "Action completed.")
                            .into(),
                    ))
                }
            }
            _ if failed && object(v).all(|(k, _)| k == "error") => (),
            _ if v.is_null() || v.as_object().is_some_and(|o| o.is_empty()) => out.push(Note(
                self.label("Keine weiteren Angaben.", "No further details.")
                    .into(),
            )),
            _ if v.is_object() => self.fields(
                out,
                v,
                if self.diagnostics {
                    &["error"]
                } else {
                    &["error", "status"]
                },
                0,
            ),
            _ => out.extend(self.value(v, "", 0)),
        }
    }

    fn file(&self, out: &mut Parts, v: &Value) {
        if self.diagnostics {
            self.fields(
                out,
                v,
                &["content", "entries", "error", "written", "deleted", "saved"],
                0,
            );
        }
        if let Some(files) = v["entries"].as_array() {
            if files.is_empty() {
                out.push(Note(
                    self.label("Dieses Verzeichnis ist leer.", "This directory is empty.")
                        .into(),
                ));
                return;
            }
            out.push(Note(format!(
                "{} {}",
                files.len(),
                self.label("Einträge", "entries")
            )));
            let items = files
                .iter()
                .map(|f| {
                    let name = f
                        .as_str()
                        .or(f["name"].as_str())
                        .unwrap_or_else(|| string(&f["path"]));
                    let dir = f["directory"] == true;
                    let kind = if f["symlink"] == true {
                        self.label("Verknüpfung", "Symlink")
                    } else if dir {
                        self.label("Verzeichnis", "Directory")
                    } else {
                        self.label("Datei", "File")
                    };
                    vec![File(name.into(), kind.into(), dir)]
                })
                .collect();
            out.push(List {
                label: self.label("Dateien", "Files").into(),
                page: 30,
                items,
            });
        } else if let Some(text) = v["content"].as_str() {
            let line = v["offset"].as_u64().unwrap_or(1);
            if let Some(total) = v["totalLines"].as_u64()
                && v["offset"].is_number()
            {
                out.push(Note(if text.is_empty() {
                    self.label("Keine Zeilen in diesem Bereich.", "No lines in this range.")
                        .into()
                } else if self.english {
                    format!("From line {line}, {total} lines in total")
                } else {
                    format!("Ab Zeile {line}, {total} Zeilen insgesamt")
                }));
            }
            let label = v["path"]
                .as_str()
                .unwrap_or(self.label("Dateiinhalt", "File contents"));
            out.push(Code {
                text: text.into(),
                label: label.into(),
                style: "",
                line,
            })
        } else if self.diagnostics {
            out.push(Note(
                if v["deleted"] == true {
                    self.label("Datei entfernt.", "File removed.")
                } else if v["written"] == true {
                    self.label("Datei gespeichert.", "File saved.")
                } else {
                    self.label("Gespeichert.", "Saved.")
                }
                .into(),
            ));
        }
    }

    fn job(&self, out: &mut Parts, name: &str, raw: &Value) {
        let v = raw.get("job").filter(|j| j.is_object()).unwrap_or(raw);
        if name == "packages_install"
            && !self.diagnostics
            && string(&v["error"]).is_empty()
            && v["exitCode"].as_i64().unwrap_or(0) == 0
        {
            return;
        }
        if name.starts_with("job_")
            && let Some(command) = v["command"].as_str()
        {
            out.push(code(command, self.label("Befehl", "Command"), "sh"))
        }
        if let Some(status) = v["status"].as_str()
            && (self.diagnostics
                || matches!(
                    status,
                    "running" | "waiting" | "failed" | "interrupted" | "timed_out"
                ))
        {
            out.push(self.status(status));
        }
        if let Some(exit) = v["exitCode"].as_i64()
            && exit != 0
        {
            out.push(Note(format!(
                "{} {exit}",
                self.label("Exit-Code", "Exit code")
            )))
        }
        if self.diagnostics {
            if raw["job"].is_object() {
                self.fields(out, raw, &["job", "error"], 0)
            }
            self.fields(
                out,
                v,
                &[
                    "command",
                    "output",
                    "error",
                    "status",
                    "exitCode",
                    "truncated",
                    "agentId",
                ],
                0,
            );
        }
        if let Some(output) = v["output"].as_str().filter(|s| !s.is_empty()) {
            self.output(out, output);
        }
        if v["truncated"] == true {
            out.push(Note(
                self.label("Ausgabe gekürzt", "Output truncated").into(),
            ));
        }
    }

    fn mcp(&self, out: &mut Parts, name: &str, v: &Value) {
        match name {
            "mcp_connect" => out.push(Text(
                self.label("MCP-Server verbunden.", "MCP server connected.")
                    .into(),
            )),
            "mcp_disconnect" => out.push(Text(
                self.label("MCP-Verbindung beendet.", "MCP server disconnected.")
                    .into(),
            )),
            _ if v["tools"].is_array() || name == "mcp_list" => {
                let tools = v["tools"].as_array();
                let items = tools.map_or_else(|| list(v), Vec::as_slice);
                if items.is_empty() {
                    let empty = if name == "mcp_list" {
                        self.label("Keine MCP-Server verbunden.", "No connected MCP servers.")
                    } else {
                        self.label("Keine passenden Werkzeuge.", "No matching tools.")
                    };
                    out.push(Note(empty.into()))
                } else {
                    out.push(List {
                        label: String::new(),
                        page: 20,
                        items: items
                            .iter()
                            .map(|item| {
                                let name = string(&item["name"]).into();
                                let mut row = vec![if tools.is_some() {
                                    Tool(name)
                                } else {
                                    Mono(name)
                                }];
                                if let Some(description) = item["description"].as_str() {
                                    row.push(Note(description.into()))
                                }
                                row
                            })
                            .collect(),
                    });
                }
                if v["hasMore"] == true {
                    out.push(Note(
                        self.label("Weitere Werkzeuge verfügbar.", "More tools available.")
                            .into(),
                    ))
                }
            }
            _ if v["inputSchema"].is_object() => {
                let schema = &v["inputSchema"];
                if let Some(description) = v["description"].as_str() {
                    out.push(Text(description.into()))
                }
                out.push(Fields(
                    object(&schema["properties"])
                        .map(|(key, field)| {
                            let required = list(&schema["required"]).iter().any(|k| k == key);
                            let desc = field["description"]
                                .as_str()
                                .unwrap_or_else(|| string(&field["type"]));
                            (
                                if required {
                                    format!("{key} *")
                                } else {
                                    key.clone()
                                },
                                vec![Text(desc.into())],
                            )
                        })
                        .collect(),
                ));
                if self.diagnostics {
                    out.extend(self.value(schema, "", 0))
                }
            }
            _ => {
                for item in list(&v["content"]) {
                    if item["omitted"] == true {
                        out.push(Note(
                            self.label(
                                "Binärinhalt wird nicht als Text angezeigt.",
                                "Binary content is not displayed as text.",
                            )
                            .into(),
                        ))
                    } else if let Some(text) = item["text"].as_str() {
                        out.push(Markdown(text.into()))
                    } else {
                        out.extend(self.value(item, "", 0))
                    }
                }
                if !v["structuredContent"].is_null() {
                    out.extend(self.value(&v["structuredContent"], "", 0))
                }
                if out.is_empty() && !v.is_null() {
                    out.extend(self.value(v, "", 0))
                }
            }
        }
    }

    fn github(&self, out: &mut Parts, v: &Value) {
        let body = decoded(v.get("body").unwrap_or(v));
        let label = self.label("GitHub-Ergebnis", "GitHub result");
        let mut parts = Vec::new();
        if let Some(status) = v["status"].as_u64() {
            parts.push(Note(format!("HTTP {status}")))
        }
        let items = body.as_array().or_else(|| {
            [
                "workflow_runs",
                "jobs",
                "check_runs",
                "pull_requests",
                "issues",
                "items",
                "repositories",
                "commits",
                "releases",
            ]
            .iter()
            .find_map(|k| body[*k].as_array())
        });
        if let Some(rows) = items {
            let total = body["total_count"].as_u64().unwrap_or(rows.len() as u64);
            parts.push(Note(format!(
                "{total} {}",
                self.label("Einträge", "entries")
            )));
        }
        if *body == "" {
            parts.push(Note(
                self.label("Keine Antwortdaten", "No response data").into(),
            ))
        }
        let rows = items.map_or_else(
            || {
                if body.is_object() {
                    std::slice::from_ref(body.as_ref())
                } else {
                    &[]
                }
            },
            Vec::as_slice,
        );
        if !rows.is_empty() {
            parts.push(List {
                label: String::new(),
                page: 12,
                items: rows
                    .iter()
                    .map(|row| {
                        let mut line = Vec::new();
                        let first = |paths: &[&str]| {
                            paths.iter().find_map(|p| {
                                row.pointer(p)
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                            })
                        };
                        let title = first(&[
                            "/display_title",
                            "/title",
                            "/name",
                            "/full_name",
                            "/message",
                            "/commit/message",
                        ])
                        .unwrap_or_else(|| {
                            row["sha"]
                                .as_str()
                                .map_or(label, |s| &s[..s.floor_char_boundary(s.len().min(12))])
                        });
                        if let Some(n) = row["number"].as_u64() {
                            line.push(Note(format!("#{n}")))
                        }
                        line.push(Link(string(&row["html_url"]).into(), title.into()));
                        if let Some(status) = first(&["/conclusion", "/state", "/status"]) {
                            line.push(self.status(match status {
                                "success" => "completed",
                                "failure" => "failed",
                                other => other,
                            }))
                        }
                        if let Some(branch) = first(&["/head_branch", "/head/ref"]) {
                            line.push(Mono(branch.into()))
                        }
                        if let Some(sha) = first(&["/head_sha", "/sha"]) {
                            line.push(Mono(sha.chars().take(8).collect()))
                        }
                        if let Some(user) = first(&["/user/login", "/actor/login"]) {
                            line.push(Note(format!("@{user}")))
                        }
                        line
                    })
                    .collect(),
            });
        }
        parts.push(Details(
            self.label("Vollständige API-Antwort", "Full API response")
                .into(),
            serde_json::to_string_pretty(v).unwrap_or_default(),
        ));
        out.push(Group(label.into(), parts))
    }
}
