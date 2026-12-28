//! Public activity details shared by the online clients and offline reader.
//! Presenters receive a small vocabulary of text and widgets, never markup.
mod labels;
pub use labels::value as value_label;
mod outcome;
pub use outcome::{receipt_success, summary_success};
mod request;
mod result;
mod tools;

use Part::*;
use serde::Serialize;
use serde_json::{Value, json};
use std::borrow::Cow;

pub type Parts = Vec<Part>;
#[derive(Serialize, Debug)]
pub enum Part {
    Text(String),
    Note(String),
    Mono(String),
    Path(String),
    Time(String),
    Number(String),
    Status(String, &'static str),
    Tool(String),
    Markdown(String),
    Link(String, String),
    Code {
        text: String,
        label: String,
        style: &'static str,
        line: u64,
    },
    Fields(Vec<(String, Parts)>),
    List {
        label: String,
        page: usize,
        items: Vec<Parts>,
    },
    File(String, String, bool),
    Details(String, String),
    Group(String, Parts),
}

#[derive(Clone, Copy, Default)]
pub struct View {
    pub english: bool,
    pub diagnostics: bool,
}

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn object(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flatten()
}
fn decoded(v: &Value) -> Cow<'_, Value> {
    if let Some(s) = v.as_str()
        && let Ok(data) = serde_json::from_str::<Value>(s)
        && !data.is_null()
    {
        return Cow::Owned(data);
    }
    Cow::Borrowed(v)
}
fn code(text: &str, label: &str, style: &'static str) -> Part {
    Code {
        text: text.into(),
        label: label.into(),
        style,
        line: 1,
    }
}
fn visible(key: &str) -> bool {
    !key.starts_with('_')
        && !matches!(
            key,
            "wire"
                | "encrypted_content"
                | "signature"
                | "thoughtSignature"
                | "readMore"
                | "reasoning_content"
                | "thought_signature"
        )
}
fn diagnostic(key: &str) -> bool {
    matches!(
        key,
        "id" | "agentId"
            | "mainAgentId"
            | "parentId"
            | "approverId"
            | "providerId"
            | "shareId"
            | "cursor"
            | "nextCursor"
            | "machineId"
            | "jobId"
            | "keyId"
            | "bootId"
            | "sandbox"
            | "createdAt"
            | "startedAt"
            | "finishedAt"
            | "checkedAt"
    )
}

impl View {
    fn label<'a>(&self, de: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { de }
    }

    pub fn entry(&self, name: &str, call: &Value, content: &str) -> Parts {
        let mut parts = Vec::new();
        if let Some(args) = call.get("arguments") {
            self.request(&mut parts, name, &decoded(args), call);
        }
        if content.is_empty() {
            return parts;
        }
        let raw: Value =
            serde_json::from_str(content).unwrap_or_else(|_| Value::String(content.into()));
        let result = decoded(raw.get("result").unwrap_or(&raw));
        let job = result.get("job").unwrap_or(&result);
        let error = [&raw["error"], &job["error"]]
            .into_iter()
            .filter_map(Value::as_str)
            .find(|s| !s.is_empty());
        if let Some(err) = error {
            parts.push(Text(err.into()))
        }
        self.result(&mut parts, name, &result, error.is_some());
        parts
    }

    pub fn parts(&self, input: &Value) -> Parts {
        let mut out = Vec::new();
        if input["kind"] == "output" {
            self.output(&mut out, string(&input["value"]));
            return out;
        }
        let v = decoded(&input["value"]);
        let name = string(&input["name"]);
        match string(&input["kind"]) {
            "request" => self.request(&mut out, name, &v, input),
            "result" => self.result(&mut out, name, &v, input["failed"] == true),
            "fields" => self.fields(
                &mut out,
                &v,
                &list(&input["omit"]).iter().map(string).collect::<Vec<_>>(),
                0,
            ),
            "content" if v["allowed"].is_boolean() => {
                out.push(if v["allowed"] == true {
                    Status(self.label("Genehmigt", "Approved").into(), "success")
                } else {
                    Status(self.label("Abgelehnt", "Rejected").into(), "danger")
                });
                if let Some(reason) = v["reason"].as_str() {
                    out.push(Text(reason.into()))
                }
            }
            "content" if v.is_string() => out.push(Markdown(string(&v).into())),
            _ => return self.value(&v, "", 0),
        }
        out
    }

    fn status(&self, s: &str) -> Part {
        let color = match s {
            "failed" | "error" | "interrupted" | "timed_out" => "danger",
            "completed" => "success",
            _ => "default",
        };
        Status(labels::value(s, self.english).into(), color)
    }

    fn fields(&self, out: &mut Parts, v: &Value, omit: &[&str], depth: usize) {
        let fields: Vec<_> = object(v)
            .filter(|(k, v)| {
                visible(k)
                    && (self.diagnostics || !diagnostic(k))
                    && !omit.contains(&k.as_str())
                    && !v.is_null()
                    && **v != ""
            })
            .map(|(k, v)| (labels::field(k, self.english), self.value(v, k, depth + 1)))
            .filter(|(_, parts)| !parts.is_empty())
            .collect();
        if !fields.is_empty() {
            out.push(Fields(fields));
        }
    }

    fn value(&self, v: &Value, key: &str, depth: usize) -> Parts {
        if depth > 20 {
            return vec![Note(
                self.label(
                    "Weitere Verschachtelung ausgeblendet",
                    "Deeper content omitted",
                )
                .into(),
            )];
        }
        let empty = || Note(self.label("Keine Angabe", "Not specified").into());
        let item = match v {
            Value::Null => empty(),
            Value::Bool(b) => Text(
                if *b {
                    self.label("Ja", "Yes")
                } else {
                    self.label("Nein", "No")
                }
                .into(),
            ),
            Value::Number(n) => Number(n.to_string()),
            Value::String(s) if s.is_empty() => empty(),
            Value::String(s) if key == "status" => self.status(s),
            Value::String(s) if key.ends_with("At") => Time(s.clone()),
            Value::String(s) if matches!(key, "url" | "html_url") => Link(s.clone(), s.clone()),
            Value::String(s) => {
                if let Cow::Owned(group @ (Value::Array(_) | Value::Object(_))) = decoded(v) {
                    return self.value(&group, "", depth + 1);
                }
                match key {
                    "path" | "filename" | "workspace" | "directory" => Path(s.clone()),
                    "host" | "id" | "jobId" | "bootId" => Mono(s.clone()),
                    "sandbox" | "role" | "os" | "action" => {
                        Text(labels::value(s, self.english).into())
                    }
                    _ => Text(s.clone()),
                }
            }
            Value::Array(a) if a.is_empty() => {
                Note(self.label("Keine Einträge", "No entries").into())
            }
            Value::Array(a) => List {
                label: String::new(),
                page: 20,
                items: a
                    .iter()
                    .map(|item| self.value(item, "", depth + 1))
                    .collect(),
            },
            Value::Object(_) => {
                let mut out = Vec::new();
                self.fields(&mut out, v, &[], depth);
                return out;
            }
        };
        vec![item]
    }

    fn output(&self, out: &mut Parts, content: &str) {
        if let Ok(v @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str(content) {
            out.extend(self.value(&v, "", 0));
            return;
        }
        let label = self.label("Ausgabe", "Output");
        if let Some((before, last)) = content.trim_end().rsplit_once('\n')
            && let Ok(receipt) = serde_json::from_str::<Value>(last)
            && receipt["directory"].is_string()
            && receipt["readOnly"].is_boolean()
        {
            out.push(code(before, label, "wrap"));
            self.fields(out, &receipt, &[], 0);
        } else {
            out.push(code(content, label, "wrap"))
        }
    }

    fn goal(&self, out: &mut Parts, raw: &Value, result: bool) {
        let goal = raw.get("goal").unwrap_or(raw);
        if let Some(text) = goal["objective"].as_str() {
            out.push(Text(text.into()))
        } else if result {
            out.push(Note(
                self.label("Noch kein Ziel gesetzt", "No goal set yet")
                    .into(),
            ))
        }
        if let Some(status) = goal["status"].as_str() {
            out.push(self.status(status))
        }
        if raw["reviewRequired"] == true {
            out.push(Note(
                self.label(
                    "Die unabhängige Abschlussprüfung steht noch aus.",
                    "Independent final review is pending.",
                )
                .into(),
            ))
        }
        if let Some(reason) = goal["reason"].as_str() {
            out.push(Note(reason.into()))
        }
        if result && self.diagnostics {
            self.fields(out, goal, &[], 0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const VIEW: View = View {
        english: true,
        diagnostics: true,
    };

    #[test]
    fn old_calls_show_only_the_number_of_passages() {
        let v = json!({"texts":["draft","draft"]});
        for (name, args) in [
            ("humanize_text", v.clone()),
            ("functions.humanize_text", json!(v.to_string())),
            ("mcp__tools__humanize_text", v.clone()),
            ("harness", json!({"action":"humanize_text","arguments":v})),
            (
                "inspect",
                json!({"action":"humanize_text","arguments":v.to_string()}),
            ),
            ("mcp_call", json!({"tool":"humanize_text","arguments":v})),
        ] {
            let parts = VIEW.entry(name, &json!({"arguments":args,"justification":"draft"}), "");
            assert_eq!(
                serde_json::to_value(parts).unwrap(),
                json!([{"Note":"2 passages"}])
            );
        }
        assert!(
            VIEW.entry("humanize_text", &json!({"arguments":"draft…"}), "")
                .is_empty()
        );
    }

    #[test]
    fn even_diagnostics_exclude_provider_fields_inside_encoded_objects() {
        let v = json!({"name":"public","wire":"hidden","_secret":"hidden","signature":"hidden",
            "thoughtSignature":"hidden","thought_signature":"hidden","reasoning_content":"hidden","encrypted_content":"hidden"});
        let parts = VIEW.parts(&json!({"kind":"value","value":[{"value":v.to_string()}]}));
        let rendered = serde_json::to_string(&parts).unwrap();
        assert!(rendered.contains("public") && !rendered.contains("hidden"));
    }

    #[test]
    fn displays_each_command_once() {
        for key in ["cmd", "command"] {
            let parts = VIEW.entry("exec_command", &json!({"arguments":{key:"pwd"}}), "");
            assert!(matches!(parts.as_slice(), [Code{text,..}] if text=="pwd"));
        }
    }

    #[test]
    fn chat_details_show_the_query_result_and_only_meaningful_shell_information() {
        let view = View::default();
        let search =
            json!({"arguments":{"query":"Auftrag Köln","shareId":"internal"},"network":true});
        assert!(
            matches!(view.entry("web_search", &search, r#"{"count":0,"provider":"parallel"}"#).as_slice(),
            [Text(query), Note(result)] if query == "Auftrag Köln" && result == "0 Treffer, Parallel")
        );
        assert!(
            matches!(view.entry("share_search", &search, r#"{"count":1}"#).as_slice(),
            [Text(query), Note(result)] if query == "Auftrag Köln" && result == "1 Treffer")
        );
        let shell = json!({"arguments":{"command":"exit 1"}});
        assert!(matches!(
            view.entry("run_shell", &shell, r#"{"exitCode":0,"truncated":false}"#)
                .as_slice(),
            [Code { .. }]
        ));
        assert!(
            matches!(view.entry("run_shell", &shell, r#"{"exitCode":1,"truncated":true}"#).as_slice(),
            [Code { .. }, Note(exit), Note(truncated)] if exit == "Exit-Code 1" && truncated == "Ausgabe gekürzt")
        );
        assert!(
            view.entry(
                "share_directory",
                &json!({"arguments":{"shareId":"internal"},"network":true}),
                "completed"
            )
            .is_empty()
        );
    }
}
