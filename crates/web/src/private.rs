//! Projection of a single authenticated private socket. No agent, history
//! query, background retry or persisted input is associated with these rows.
use crate::conversation::{Attachment, Conversation, Message};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Update {
    Ready {
        model: String,
        #[serde(default, rename = "providerKind")]
        provider_kind: String,
        #[serde(default)]
        effort: String,
        #[serde(default)]
        levels: Value,
        search: String,
        vm: bool,
    },
    Repository {
        accepted: bool,
        sources: Value,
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
    Accepted {
        id: String,
    },
    Rejected {
        id: String,
        #[serde(default)]
        more: bool,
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
        more: bool,
    },
    Retry,
    Resuming,
    Error,
}

#[derive(Deserialize)]
pub struct Transfer {
    #[serde(default, rename = "mimeType")]
    pub mime_type: String,
    pub name: String,
    pub data: String,
}

#[derive(Default)]
pub struct Session {
    pub chat: Conversation,
    pub model: String,
    pub provider_kind: String,
    pub repositories: Value,
    pub public_key: Option<(String, String)>,
    pub effort: String,
    pub levels: Value,
    pub search: String,
    pub vm: bool,
    pub busy: bool,
    pub stopping: bool,
    pub files: HashMap<String, String>,
}

impl Session {
    pub fn sent(&mut self, id: &str, mut content: String, file: Option<String>) {
        if let Some(name) = file {
            content.push_str(&format!("\nAnhang · {name}"));
        }
        self.busy = true;
        self.chat.messages.insert(
            0,
            Message {
                id: format!("user/{id}"),
                role: "user".into(),
                content,
                ..Default::default()
            },
        );
    }

    fn item(&mut self, role: &str, key: &str) -> &mut Message {
        let id = format!("{role}/{key}");
        let messages = &mut self.chat.messages;
        let index = messages.iter().position(|m| m.id == id).unwrap_or_else(|| {
            messages.insert(
                0,
                Message {
                    id,
                    role: role.to_owned(),
                    ..Default::default()
                },
            );
            0
        });
        &mut messages[index]
    }

    pub fn receive(&mut self, frame: Update) -> Result<(), &'static str> {
        match frame {
            Update::Ready {
                model,
                provider_kind,
                effort,
                levels,
                search,
                vm,
            } => {
                self.provider_kind = provider_kind;
                self.effort = effort;
                self.levels = levels;
                self.model = model;
                self.search = search;
                self.vm = vm;
            }
            Update::Repository { accepted, sources } => {
                if !accepted {
                    return Err(
                        "Die Git-Quelle konnte nicht geändert werden. Bitte prüfe Adresse und Zugriffsart.",
                    );
                }
                self.repositories = sources;
            }
            Update::Ssh {
                accepted,
                key,
                compatible,
            } => {
                if !accepted {
                    return Err("Kein SSH-Schlüssel verfügbar.");
                }
                self.public_key = Some((key, compatible));
            }
            Update::Thinking { accepted, effort } => {
                if !accepted {
                    return Err("Denkaufwand konnte nicht geändert werden.");
                }
                self.effort = effort;
            }
            Update::Accepted { id } => {
                if self
                    .chat
                    .messages
                    .iter()
                    .any(|m| m.id == format!("user/{id}"))
                {
                    self.busy = true;
                }
            }
            Update::Rejected { id, more } => {
                self.busy = more;
                self.item("user", &id)
                    .content
                    .push_str("\n· Nicht übernommen");
                return Err("Diese Nachricht wurde nicht übernommen.");
            }
            Update::Delta { id, text } => {
                let row = self.item("assistant", &id);
                row.streaming = true;
                row.formatted.take();
                row.content.push_str(&text);
            }
            Update::Message { id, text } => {
                let row = self.item("assistant", &id);
                row.streaming = false;
                row.formatted.take();
                row.content = text;
            }
            Update::Tool { id, activity } => {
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
                        }],
                        ..Default::default()
                    },
                );
            }
            Update::Retry => {
                self.chat.messages.retain(|m| !m.streaming);
                self.chat.agent_run_state = Some(crate::conversation::Run {
                    phase: "retrying_turn".into(),
                });
            }
            Update::Resuming => self.chat.agent_run_state = None,
            Update::Done { more } => {
                self.chat.agent_run_state = None;
                self.busy = more;
                self.stopping = false;
            }
            Update::Error => {
                self.chat.agent_run_state = None;
                self.chat.messages.retain(|m| !m.streaming);
                self.busy = false;
                self.stopping = false;
                return Err("Antwort abgebrochen oder nicht verfügbar.");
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
        s.receive(Update::Retry).unwrap();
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
            .get_or_init(|| crate::markdown::parse(&latest.content));
        s.receive(event(
            json!({"type":"tool","id":"t","activity":{"name":"run_code","content":"running"}}),
        ))
        .unwrap();
        s.sent("2", "change".into(), Some("params.txt".into()));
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
        assert!(s.chat.messages[0].content.contains("params.txt"));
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
        assert!(s.receive(Update::Error).is_err());
        assert!(!s.chat.messages.iter().any(|m| m.content == "discard me"));
        assert!(s.chat.messages.iter().any(|m| m.content == "Start"));
    }
}
