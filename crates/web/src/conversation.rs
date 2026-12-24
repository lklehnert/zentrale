use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Route {
    #[default]
    Home,
    Chat(String),
    Project(String, String),
}

impl Route {
    pub fn parse(hash: &str) -> Self {
        let (path, query) = hash.split_once('?').unwrap_or((hash, ""));
        let parts: Vec<_> = path.trim_start_matches("#/").split('/').collect();
        let valid = |id: &str| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        };
        match parts.as_slice() {
            ["chats", id] if valid(id) => Self::Chat(id.to_string()),
            ["projects", id] if valid(id) => {
                let agent = query
                    .split('&')
                    .find_map(|s| s.strip_prefix("agent="))
                    .filter(|agent| valid(agent))
                    .unwrap_or("");
                Self::Project(id.to_string(), agent.to_string())
            }
            _ => Self::Home,
        }
    }

    pub fn path(&self) -> String {
        match self {
            Self::Home => "#/chats".into(),
            Self::Chat(id) => format!("#/chats/{id}"),
            Self::Project(id, agent) if agent.is_empty() => format!("#/projects/{id}"),
            Self::Project(id, agent) => format!("#/projects/{id}?agent={agent}"),
        }
    }
}

#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub name: String,
    pub status: String,
    pub role: String,
    pub archived: bool,
    pub error: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Index {
    pub projects: Vec<Item>,
    pub pinned: Vec<Item>,
    pub chats: Vec<Item>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Conversation {
    pub agent: Option<Item>,
    pub agents: Vec<Item>,
    pub messages: Vec<Message>,
    pub agent_run_state: Option<Run>,
    pub goal: Option<Goal>,
    pub project: Option<Item>,
}

#[derive(Deserialize)]
pub struct Goal {
    pub objective: String,
    pub status: String,
}

#[derive(Deserialize)]
pub struct Run {
    pub phase: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub role: String,
    pub content: String,
    pub tool_name: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Frame {
    pub id: String,
    pub agent_id: String,
    pub revision: u64,
    pub snapshot: bool,
    pub status: String,
    pub reasoning: String,
    pub text: String,
    pub delta: String,
}

impl Conversation {
    pub fn receive(&self, visible: &mut Option<Frame>, frame: Frame) {
        if self.agent.as_ref().map(|a| &a.id) != Some(&frame.agent_id)
            || !frame.reasoning.is_empty()
            || self.messages.iter().any(|m| m.id == frame.id)
        {
            return;
        }
        let previous = visible.as_mut().filter(|v| v.id == frame.id);
        if previous
            .as_ref()
            .is_some_and(|v| v.revision > frame.revision)
        {
            return;
        }
        if frame.status != "running" {
            if previous.is_some() {
                *visible = None;
            }
        } else if frame.snapshot {
            *visible = Some(frame);
        } else if let Some(old) = previous {
            if old.revision.checked_add(1) == Some(frame.revision) {
                old.text.push_str(&frame.delta);
                old.revision = frame.revision;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_conversation_types_use_the_same_transcript() {
        let index:Index=serde_json::from_str(r#"{"projects":[{"id":"p","name":"Demo"}],"chats":[{"id":"a","status":"running"}],"pinned":[]}"#).unwrap();
        assert_eq!(index.projects[0].name, "Demo");
        assert_eq!(index.chats[0].status, "running");
        let chat:Conversation=serde_json::from_str(r#"{"agent":{"id":"a","name":"Demo"},"messages":[{"id":"m","role":"user","content":"one"}],"agentRunState":{"phase":"retrying_turn"}}"#).unwrap();
        assert_eq!(chat.agent_run_state.unwrap().phase, "retrying_turn");
        assert!(chat.goal.is_none());
        let project:Conversation=serde_json::from_str(r#"{"agent":{"id":"b"},"messages":[{"id":"n","role":"user","content":"one"}],"goal":{"status":"active","objective":"Demo"}}"#).unwrap();
        let goal = project.goal.unwrap();
        assert_eq!(
            (goal.objective.as_str(), goal.status.as_str()),
            ("Demo", "active")
        );
        assert_eq!(chat.messages[0].content, project.messages[0].content);
    }

    #[test]
    fn no_cross_conversation_or_unverified_final_text() {
        let thread = Conversation {
            agent: Some(Item {
                id: "a".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut live = None;
        let frame = |revision| Frame {
            id: "m".into(),
            agent_id: "a".into(),
            revision,
            status: "running".into(),
            ..Default::default()
        };
        thread.receive(
            &mut live,
            Frame {
                text: "Hi".into(),
                snapshot: true,
                ..frame(1)
            },
        );
        thread.receive(
            &mut live,
            Frame {
                delta: "!".into(),
                ..frame(2)
            },
        );
        thread.receive(
            &mut live,
            Frame {
                delta: "duplicate".into(),
                ..frame(2)
            },
        );
        thread.receive(
            &mut live,
            Frame {
                agent_id: "b".into(),
                snapshot: true,
                ..frame(3)
            },
        );
        thread.receive(
            &mut live,
            Frame {
                reasoning: "text".into(),
                snapshot: true,
                ..frame(3)
            },
        );
        thread.receive(
            &mut live,
            Frame {
                delta: "gap".into(),
                ..frame(4)
            },
        );
        assert_eq!(live.unwrap().text, "Hi!");
        let mut live = Some(frame(2));
        thread.receive(
            &mut live,
            Frame {
                status: "discarded".into(),
                ..frame(3)
            },
        );
        assert!(live.is_none());
    }

    #[test]
    fn routes_round_trip() {
        for path in ["#/projects/p", "#/projects/p?agent=a_1", "#/chats/id-2"] {
            assert_eq!(Route::parse(path).path(), path);
        }
        assert_eq!(Route::parse("#/chats/../../foreign"), Route::Home);
    }
}
