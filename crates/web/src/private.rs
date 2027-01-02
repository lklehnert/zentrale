//! Projection of a single authenticated private socket. No agent, history
//! query, background retry or persisted input is associated with these rows.
use crate::conversation::{Attachment, Conversation, Message};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Update {
    #[cfg(target_arch = "wasm32")]
    Terminal {
        id: String,
        frame: Value,
    },
    #[serde(rename = "vm_starting")]
    VmStarting,
    Ready {
        model: String,
        #[serde(default, rename = "modelName")]
        model_name: String,
        #[serde(default, rename = "providerKind")]
        provider_kind: String,
        #[serde(default, rename = "providerBrand")]
        provider_brand: String,
        #[serde(default)]
        effort: String,
        #[serde(default)]
        levels: Value,
        search: String,
        vm: bool,
        #[serde(default)]
        uploads: bool,
    },
    Ssh {
        accepted: bool,
        key: String,
        #[serde(default, rename = "compatiblePublicKey")]
        compatible: String,
    },
    Thinking {
        effort: String,
        accepted: bool,
    },
    Search {
        enabled: bool,
    },
    Placement {
        error: Option<String>,
    },
    Accepted {
        id: String,
    },
    Rejected {
        id: String,
        #[serde(default)]
        more: bool,
    },
    Preview {
        id: String,
        text: String,
    },
    #[serde(rename = "reasoning_preview")]
    ReasoningPreview {
        text: String,
    },
    Discard {
        id: String,
    },
    Delta {
        id: String,
        text: String,
    },
    Message {
        id: String,
        text: String,
    },
    Tool {
        id: String,
        activity: Value,
    },
    File {
        file: Transfer,
    },
    Done {
        #[serde(default)]
        text: String,
        #[serde(default)]
        more: bool,
        #[serde(rename = "durationMillis")]
        duration_millis: Option<u64>,
    },
    Retry {
        retry: Option<zentrale_engine::receipt::ModelRetry>,
    },
    Resuming,
    Error {
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        retryable: bool,
    },
}

#[derive(Deserialize)]
pub struct Transfer {
    #[serde(default, rename = "mimeType")]
    pub mime_type: String,
    pub name: String,
    pub data: String,
}

pub struct Delivery {
    pub file: Option<(String, u64)>,
    pub status: &'static str,
}

#[derive(Default)]
pub struct Session {
    pub chat: Conversation,
    pub model: String,
    model_name: String,
    pub provider_kind: String,
    provider_brand: String,
    pub public_key: Option<(String, String)>,
    pub effort: String,
    pub levels: Value,
    pub search: String,
    pub vm: bool,
    pub uploads: bool,
    pub busy: bool,
    pub stopping: bool,
    pub failed: Option<(String, String)>,
    pub reasoning_preview: String,
    pub files: HashMap<String, String>,
    pub changed: Option<usize>,
    turn: u64,
}

impl Session {
    pub fn sent(&mut self, id: &str, content: String, file: Option<(String, u64)>) {
        self.changed = Some(0);
        self.failed = None;
        self.busy = true;
        self.chat.messages.insert(
            0,
            Message {
                id: format!("user/{id}"),
                role: "user".into(),
                delivery: Some(Delivery {
                    file,
                    status: "pending",
                }),
                content,
                ..Default::default()
            },
        );
    }

    fn item(&mut self, role: &str, key: &str) -> &mut Message {
        let id = format!("{role}/{}/{key}", self.turn);
        let messages = &mut self.chat.messages;
        let index = messages.iter().position(|m| m.id == id).unwrap_or_else(|| {
            let mut item = Message {
                id,
                role: role.to_owned(),
                ..Default::default()
            };
            if matches!(role, "assistant" | "preview") {
                item.model_name = self.model_name.clone();
                item.provider_brand = self.provider_brand.clone();
            }
            messages.insert(0, item);
            0
        });
        self.changed = Some(index);
        &mut messages[index]
    }

    fn delivery(&mut self, id: &str) -> Option<&mut Delivery> {
        let id = format!("user/{id}");
        let idx = self.chat.messages.iter().position(|m| m.id == id)?;
        self.changed = Some(idx);
        self.chat.messages[idx].delivery.as_mut()
    }

    pub fn receive(&mut self, frame: Update) -> Result<(), String> {
        self.changed = None;
        if matches!(
            &frame,
            Update::Discard { .. }
                | Update::Preview { .. }
                | Update::Delta { .. }
                | Update::Message { .. }
                | Update::Tool { .. }
                | Update::VmStarting
                | Update::Retry { .. }
                | Update::Done { .. }
                | Update::Error { .. }
                | Update::Rejected { more: false, .. }
        ) {
            self.reasoning_preview.clear();
        }
        match frame {
            #[cfg(target_arch = "wasm32")]
            Update::Terminal { .. } => (),
            Update::Ready {
                model,
                model_name,
                provider_kind,
                provider_brand,
                effort,
                levels,
                search,
                vm,
                uploads,
            } => {
                self.provider_kind = provider_kind;
                self.provider_brand = provider_brand;
                self.effort = effort;
                self.levels = levels;
                self.model_name = if model_name.is_empty() {
                    model.clone()
                } else {
                    model_name
                };
                self.model = model;
                self.search = search;
                self.vm = vm;
                self.uploads = uploads || vm;
            }
            Update::Placement { error } => {
                if let Some(error) = error {
                    return Err(error);
                }
            }
            Update::Search { enabled } => {
                self.search = if enabled { "on" } else { "off" }.into();
            }
            Update::Ssh {
                accepted,
                key,
                compatible,
            } => {
                if !accepted {
                    return Err("Kein SSH-Schlüssel verfügbar.".into());
                }
                self.public_key = Some((key, compatible));
            }
            Update::Thinking { accepted, effort } => {
                if !accepted {
                    return Err("Denkaufwand konnte nicht geändert werden.".into());
                }
                self.effort = effort;
            }
            Update::Accepted { id } => {
                if let Some(d) = self.delivery(&id) {
                    d.status = "accepted";
                    self.busy = true;
                }
            }
            Update::Rejected { id, more } => {
                if let Some(d) = self.delivery(&id) {
                    d.status = "rejected"
                }
                self.busy = more;
            }
            Update::Discard { id } => {
                let key = format!("preview/{}/{id}", self.turn);
                self.chat.messages.retain(|m| m.id != key);
            }
            Update::ReasoningPreview { text } => {
                if self.busy {
                    self.chat.agent_run_state = None;
                    self.reasoning_preview = text;
                }
            }
            Update::Preview { ref id, ref text } | Update::Delta { ref id, ref text } => {
                let key = if matches!(frame, Update::Preview { .. }) {
                    "preview"
                } else {
                    "assistant"
                };
                let row = self.item(key, id);
                if key == "preview" {
                    row.role = "assistant".into();
                }
                row.streaming = true;
                row.formatted.take();
                row.content.push_str(text);
            }
            Update::Message { id, text } => {
                let row = self.item("assistant", &id);
                row.streaming = false;
                row.formatted.take();
                row.content = text;
            }
            Update::Tool { id, activity } => {
                self.chat.agent_run_state = None;
                let row = self.item("tool", &id);
                row.tool_name = activity["name"].as_str().map(str::to_owned);
                row.activities = vec![activity];
            }
            Update::File { file } => {
                let id = format!("file/{}", self.files.len());
                self.files.insert(id.clone(), file.data);
                self.chat.messages.insert(
                    0,
                    Message {
                        id: id.clone(),
                        role: "file".into(),
                        attachments: vec![Attachment {
                            id,
                            name: file.name,
                            mime_type: file.mime_type,
                            size: None,
                        }],
                        ..Default::default()
                    },
                );
            }
            Update::VmStarting => {
                self.chat.agent_run_state = Some(crate::conversation::Run {
                    phase: "starting_vm".into(),
                    retry: None,
                });
            }
            Update::Retry { retry } => {
                self.chat.messages.retain(|m| !m.streaming);
                self.chat.agent_run_state = Some(crate::conversation::Run {
                    phase: "retrying_turn".into(),
                    retry,
                });
            }
            Update::Resuming => self.chat.agent_run_state = None,
            Update::Done {
                more,
                text,
                duration_millis,
            } => {
                // Older servers only attached the verified answer to "done".
                // A tool or a subsequent input may already precede it in the list.
                if !text.is_empty() {
                    let prefix = format!("assistant/{}/", self.turn);
                    let last = self
                        .chat
                        .messages
                        .iter_mut()
                        .find(|m| m.id.starts_with(&prefix));
                    match last {
                        Some(row) if row.streaming => {
                            row.streaming = false;
                            row.formatted.take();
                            row.content = text;
                            row.duration_millis = duration_millis;
                        }
                        Some(row) if row.content == text => {
                            row.duration_millis = duration_millis;
                        }
                        _ => {
                            self.chat.messages.insert(
                                0,
                                Message {
                                    id: format!("done/{}", self.chat.messages.len()),
                                    role: "assistant".into(),
                                    model_name: self.model_name.clone(),
                                    provider_brand: self.provider_brand.clone(),
                                    content: text,
                                    duration_millis,
                                    ..Default::default()
                                },
                            );
                        }
                    }
                }
                self.chat.messages.retain(|m| !m.streaming);
                if !more {
                    for d in self
                        .chat
                        .messages
                        .iter_mut()
                        .filter_map(|m| m.delivery.as_mut())
                        .filter(|d| d.status == "pending")
                    {
                        d.status = "accepted";
                    }
                }
                self.chat.agent_run_state = None;
                self.turn += 1;
                self.busy = more;
                self.stopping = false;
            }
            Update::Error {
                error,
                id,
                retryable,
            } => {
                self.chat.agent_run_state = None;
                self.chat.messages.retain(|m| !m.streaming);
                for m in &mut self.chat.messages {
                    if let Some(d) = m.delivery.as_mut().filter(|d| d.status == "pending") {
                        d.status = "rejected"
                    }
                    for activity in &mut m.activities {
                        let Some(value) = activity["content"]
                            .as_str()
                            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                        else {
                            continue;
                        };
                        let result = value.get("result").unwrap_or(&value);
                        if result.get("job").unwrap_or(result)["status"] == "running" {
                            activity["content"] =
                                Value::String(r#"{"error":"Abgebrochen"}"#.into());
                        }
                    }
                }
                self.turn += 1;
                self.busy = false;
                self.stopping = false;
                let reason =
                    error.unwrap_or_else(|| "Antwort abgebrochen oder nicht verfügbar.".into());
                if let Some(id) = id.filter(|_| retryable) {
                    self.failed = Some((id, reason));
                } else {
                    return Err(reason);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn provisional_text_is_never_promoted_by_a_reused_id_or_done_frame() {
        let mut s = Session::default();
        for update in [
            json!({"type":"message","id":"same","text":"confirmed"}),
            json!({"type":"preview","id":"same","text":"provisional"}),
            json!({"type":"preview","id":"same","text":" here"}),
        ] {
            s.receive(serde_json::from_value(update).unwrap()).unwrap();
        }
        let m = &s.chat.messages[0];
        assert!(m.role == "assistant" && m.streaming && m.content == "provisional here");
        s.receive(Update::Discard { id: "same".into() }).unwrap();
        assert_eq!(s.chat.messages.len(), 1);
        s.receive(Update::Preview {
            id: "pending".into(),
            text: "discard me".into(),
        })
        .unwrap();
        s.receive(Update::Done {
            text: "confirmed".into(),
            more: false,
            duration_millis: Some(711_000),
        })
        .unwrap();
        assert_eq!(s.chat.messages.len(), 1);
        assert_eq!(s.chat.messages[0].content, "confirmed");
        assert_eq!(s.chat.messages[0].duration_millis, Some(711_000));
    }
    #[test]
    fn failed_preview_cannot_replace_a_prior_turn_or_leave_a_tool_running() {
        let mut s = Session::default();
        for update in [
            json!({"type":"message","id":"same","text":"confirmed"}),
            json!({"type":"done","text":"confirmed"}),
            json!({"type":"delta","id":"same","text":"temporary"}),
            json!({"type":"tool","id":"t","activity":{"content":r#"{"result":{"job":{"status":"running"}}}"#}}),
        ] {
            s.receive(serde_json::from_value(update).unwrap()).unwrap()
        }
        s.sent("steer", "pending".into(), None);
        assert!(
            s.receive(Update::Error {
                error: None,
                id: None,
                retryable: false
            })
            .is_err()
        );
        assert_eq!(s.chat.messages.len(), 3);
        assert_eq!(
            s.chat.messages[0].delivery.as_ref().unwrap().status,
            "rejected"
        );
        assert_eq!(
            s.chat.messages[1].activities[0]["content"],
            r#"{"error":"Abgebrochen"}"#
        );
        assert_eq!(s.chat.messages[2].content, "confirmed");
        s.receive(Update::Done {
            more: false,
            text: "confirmed".into(),
            duration_millis: None,
        })
        .unwrap();
        assert_eq!(s.chat.messages.len(), 4);
    }

    #[test]
    fn interleaved_updates_keep_the_order_and_replace_results() {
        let mut s = Session::default();
        let event = |v: Value| serde_json::from_value(v).unwrap();
        s.receive(event(
            json!({"type":"ready","model":"m","search":"off","vm":true}),
        ))
        .unwrap();
        s.sent("1", "initial".into(), None);
        s.receive(event(json!({"type":"delta","id":"a","text":"Sta"})))
            .unwrap();
        let latest = &s.chat.messages[0];
        assert!(latest.streaming);
        s.receive(event(json!({"type":"retry","retry":{"reason":"Timeout","attempt":2,"maxAttempts":3,"delaySeconds":4,"retryAtMillis":5000}}))).unwrap();
        assert_eq!(
            s.chat
                .agent_run_state
                .as_ref()
                .unwrap()
                .retry
                .as_ref()
                .unwrap()
                .attempt,
            2
        );
        assert_eq!(
            s.chat.agent_run_state.as_ref().unwrap().phase,
            "retrying_turn"
        );
        assert!(s.busy && !s.chat.messages.iter().any(|m| m.streaming));
        s.receive(Update::Resuming).unwrap();
        assert!(s.chat.agent_run_state.is_none());
        s.receive(event(json!({"type":"delta","id":"a","text":"Sta"})))
            .unwrap();
        let latest = &s.chat.messages[0];
        latest
            .formatted
            .get_or_init(|| crate::markdown::parse_answer(&latest.content));
        s.receive(event(
            json!({"type":"tool","id":"t","activity":{"name":"run_code","content":"running"}}),
        ))
        .unwrap();
        s.sent("2", "change".into(), Some(("params.txt".into(), 3)));
        s.receive(event(json!({"type":"message","id":"a","text":"Start"})))
            .unwrap();
        s.receive(event(
            json!({"type":"tool","id":"t","activity":{"name":"run_code","content":"result"}}),
        ))
        .unwrap();
        s.receive(event(json!({"type":"done","text":"Start","more":true})))
            .unwrap();
        assert!(s.busy);
        assert_eq!(s.chat.messages.len(), 4);
        assert_eq!(s.chat.messages[2].content, "Start");
        assert!(!s.chat.messages[2].streaming && s.chat.messages[2].formatted.get().is_none());
        assert_eq!(s.chat.messages[1].activities[0]["content"], "result");
        assert_eq!(
            s.chat.messages[0]
                .delivery
                .as_ref()
                .unwrap()
                .file
                .as_ref()
                .unwrap()
                .0,
            "params.txt"
        );
        assert!(s.chat.agent.is_none());
        s.receive(event(
            json!({"type":"file","file":{"name":"out","data":"YWJj"}}),
        ))
        .unwrap();
        assert_eq!(s.files[&s.chat.messages[0].attachments[0].id], "YWJj");
        s.receive(event(json!({"type":"done"}))).unwrap();
        assert!(!s.busy);
        assert!(Session::default().files.is_empty());
        s.receive(event(
            json!({"type":"delta","id":"unconfirmed","text":"discard me"}),
        ))
        .unwrap();
        assert!(
            s.receive(Update::Error {
                error: None,
                id: None,
                retryable: false
            })
            .is_err()
        );
        assert!(!s.chat.messages.iter().any(|m| m.content == "discard me"));
        assert!(s.chat.messages.iter().any(|m| m.content == "Start"));
    }
}
