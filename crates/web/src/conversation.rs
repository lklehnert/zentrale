use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Route {
    #[default]
    Home,
    Chat(String),
    Legacy(String, String),
}

pub use zentrale_engine::attachments::valid_id;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editor {
    pub workspace: String,
    pub agent: String,
}

impl Editor {
    pub fn parse(hash: &str) -> Option<Self> {
        let target = hash.strip_prefix("#/editor/")?;
        let (workspace, query) = target.split_once('?').unwrap_or((target, ""));
        let agent = query.strip_prefix("agent=").unwrap_or("");
        if !valid_id(workspace) || (!query.is_empty() && !valid_id(agent)) {
            return None;
        }
        Some(Self {
            workspace: workspace.to_owned(),
            agent: agent.to_owned(),
        })
    }

    pub fn session_url(&self, session: &str, path: &str) -> Option<String> {
        let (prefix, query) = path.split_once('?').unwrap_or((path, ""));
        if !valid_id(session)
            || prefix != format!("/ide/{}/{session}/", self.workspace)
            || query.contains('#')
            || query.chars().any(char::is_control)
        {
            return None;
        }
        Some(path.to_owned())
    }
}

impl Route {
    pub fn parse(hash: &str) -> Self {
        let (path, query) = hash.split_once('?').unwrap_or((hash, ""));
        let parts: Vec<_> = path.trim_start_matches("#/").split('/').collect();
        match parts.as_slice() {
            ["chats", id] if valid_id(id) => Self::Chat(id.to_string()),
            ["projects", id] if valid_id(id) => {
                let agent = query
                    .split('&')
                    .find_map(|s| s.strip_prefix("agent="))
                    .filter(|agent| valid_id(agent))
                    .unwrap_or("");
                Self::Legacy(id.to_string(), agent.to_string())
            }
            _ => Self::Home,
        }
    }

    pub fn path(&self) -> String {
        match self {
            Self::Home => "#/chats".into(),
            Self::Chat(id) => format!("#/chats/{id}"),
            Self::Legacy(id, agent) if agent.is_empty() => format!("#/projects/{id}"),
            Self::Legacy(id, agent) => format!("#/projects/{id}?agent={agent}"),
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
    pub approver_id: String,
    pub parent_id: String,
    pub chat_named: bool,
    pub chat_pinned: bool,
    pub require_vpn: bool,
    pub task_sources: Vec<serde_json::Value>,
    pub project_id: String,
    pub error: Option<String>,
}

impl Item {
    pub fn display_name(&self, localize: fn(&'static str) -> &'static str) -> String {
        if self.name.trim().is_empty() {
            localize("Unbenannte Unterhaltung").into()
        } else if !self.chat_named && self.project_id.is_empty() && self.name == "New chat" {
            localize("Neuer Chat").into()
        } else {
            self.name.clone()
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Index {
    pub chats: Vec<Item>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Conversation {
    pub agent: Option<Item>,
    pub conversation_models: serde_json::Value,
    pub messages: Vec<Message>,
    #[serde(skip)]
    pub more: bool,
    pub agent_run_state: Option<Run>,
    pub goal: Option<Goal>,
    pub permission: String,
    pub archived: bool,
    pub workspace_name: String,
    pub questions: Vec<Question>,
    pub jobs: Vec<serde_json::Value>,
    pub agent_inputs: Vec<Instruction>,
}

#[derive(Deserialize)]
pub struct Question {
    pub id: String,
    pub title: String,
    pub mode: String,
    pub status: String,
    pub options: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instruction {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    pub status: String,
    pub delivered_at: String,
}

impl Instruction {
    pub fn label(&self) -> String {
        std::iter::once(self.text.trim())
            .chain(self.attachments.iter().map(|file| file.name.as_str()))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub fn waiting(&self) -> bool {
        zentrale_engine::receipt::Receipt {
            status: &self.status,
            delivered: !self.delivered_at.starts_with("0001-"),
            awaiting: false,
        }
        .waiting()
    }
}

#[derive(Deserialize)]
pub struct Attachment {
    #[serde(default, rename = "mimeType")]
    pub mime_type: String,
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Preview {
    Image(&'static str),
    Text,
    Pdf,
    Gaeb,
    Office(&'static str),
}

impl Preview {
    pub fn workspace(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        let ext = lower.rsplit('.').next()?;
        let mime = match ext {
            "png" => "image/png", "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp", "gif" => "image/gif", "pdf" => "application/pdf",
            _ if "readme license dockerfile makefile gemfile rakefile".split_whitespace().any(|f| f==lower)
                || concat!("md markdown mdown rst log txt tsv csv json jsonl xml svg html css js ts jsx tsx mjs cjs vue mdx ",
                  "rs go c cc cpp h hpp py sh bash php sql diff patch java rb toml ini conf yaml yml swift ",
                  "tex kt lua r graphql cs scala pl ps1 gitignore gitconfig gitmodules gitattributes editorconfig")
                    .split_whitespace().any(|s| s==ext) => "text/plain",
            _ => "",
        };
        Attachment::kind(name, mime, false)
    }
}

pub fn office_editor(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "doc" | "docx" => Some("documenteditor"),
        "xls" | "xlsx" => Some("spreadsheeteditor"),
        "ppt" | "pptx" => Some("presentationeditor"),
        _ => None,
    }
}

impl Attachment {
    // Inline image and text display uses the detected type. Office files
    // always go through the isolated converter, even when labeled as ZIP.
    pub fn preview(&self, private: bool) -> Option<Preview> {
        Self::kind(&self.name, &self.mime_type, private)
    }
    pub fn kind(name: &str, mime: &str, private: bool) -> Option<Preview> {
        match mime.split(';').next()?.trim() {
            "image/png" => Some(Preview::Image("image/png")),
            "image/jpeg" => Some(Preview::Image("image/jpeg")),
            "image/gif" => Some(Preview::Image("image/gif")),
            "image/webp" => Some(Preview::Image("image/webp")),
            mime if crate::gaeb::matches(name, mime) => Some(Preview::Gaeb),
            // The embedded PDF viewer has its own persistent history.
            "application/pdf" if !private => Some(Preview::Pdf),
            mime if mime.starts_with("text/")
                || matches!(
                    mime,
                    "application/json" | "application/xml" | "image/svg+xml"
                ) =>
            {
                Some(Preview::Text)
            }
            _ if !private => office_editor(name).map(Preview::Office),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
pub struct Goal {
    #[serde(default)]
    pub id: String,
    pub objective: String,
    pub status: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub evidence: Option<String>,
}

#[derive(Deserialize)]
pub struct Run {
    pub phase: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Message {
    #[serde(skip)]
    pub formatted: std::cell::OnceCell<Vec<crate::markdown::Block>>,
    #[serde(skip)]
    pub streaming: bool,
    #[serde(skip)]
    pub delivery: Option<crate::private::Delivery>,
    pub id: String,
    pub role: String,
    pub content: String,
    pub created_at: String,
    pub call_id: String,
    pub tool_name: Option<String>,
    pub tool_command: Option<String>,
    pub activities: Vec<serde_json::Value>,
    pub changes: Vec<serde_json::Value>,
    pub change: Option<serde_json::Value>,
    pub attachments: Vec<Attachment>,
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
    pub fn can_write(&self) -> bool {
        !self.archived && matches!(self.permission.as_str(), "owner" | "editor")
    }

    // The API orders pages newest first by its database cursor, including
    // imported rows with timezone offsets. Only reverse at display time.
    pub fn replace_recent(&mut self, mut fresh: Self) {
        fresh.more = fresh.messages.len() == 100;
        if fresh.more
            && self.agent.as_ref().map(|a| &a.id) == fresh.agent.as_ref().map(|a| &a.id)
            && let Some(last) = fresh.messages.last()
            && let Some(index) = self.messages.iter().position(|m| m.id == last.id)
        {
            fresh.messages.extend(self.messages.drain(index + 1..));
            fresh.more = self.more;
        }
        *self = fresh;
    }

    pub fn append_page(&mut self, cursor: &str, page: Vec<Message>) -> bool {
        if self.messages.last().is_none_or(|m| m.id != cursor) {
            return false;
        }
        self.more = page.len() == 100;
        self.messages.extend(page);
        true
    }
    pub fn open_questions(&self) -> impl Iterator<Item = &Question> {
        self.questions.iter().filter(|q| q.status == "open")
    }
}

// A socket sends current snapshots before the first GraphQL result, and
// keeps sending changes when the user switches conversations.
#[derive(Default)]
pub struct Streams(std::collections::HashMap<String, Frame>);

impl Streams {
    pub fn visible(&self, thread: &Conversation) -> Option<&Frame> {
        let frame = self.0.get(&thread.agent.as_ref()?.id)?;
        (!thread.messages.iter().any(|m| m.id == frame.id)).then_some(frame)
    }

    pub fn receive(&mut self, frame: Frame) {
        if !frame.reasoning.is_empty() || frame.agent_id.is_empty() || frame.id.is_empty() {
            return;
        }
        let previous = self.0.get_mut(&frame.agent_id).filter(|v| v.id == frame.id);
        if previous
            .as_ref()
            .is_some_and(|v| v.revision > frame.revision)
        {
            return;
        }
        if frame.status != "running" {
            if previous.is_some() {
                self.0.remove(&frame.agent_id);
            }
        } else if frame.snapshot {
            self.0.insert(frame.agent_id.clone(), frame);
        } else if let Some(old) = previous
            && old.revision.checked_add(1) == Some(frame.revision)
        {
            old.text.push_str(&frame.delta);
            old.revision = frame.revision;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_conversation_types_use_the_same_transcript() {
        let index:Index=serde_json::from_str(r#"{"projects":[{"id":"p","name":"Demo"}],"chats":[{"id":"a","status":"running"}],"pinned":[]}"#).unwrap();
        assert_eq!(index.chats[0].id, "a");
        assert_eq!(index.chats[0].status, "running");
        let chat:Conversation=serde_json::from_str(r#"{"agent":{"id":"a","name":"Demo"},"messages":[{"id":"m","role":"user","content":"one"}],"agentRunState":{"phase":"retrying_turn"}}"#).unwrap();
        assert_eq!(
            chat.agent_run_state.as_ref().unwrap().phase,
            "retrying_turn"
        );
        assert!(chat.goal.is_none());
        assert!(!chat.can_write());
        let project:Conversation=serde_json::from_str(r#"{"agent":{"id":"b"},"messages":[{"id":"n","role":"user","content":"one"}],"goal":{"id":"g","status":"active","objective":"Demo","reason":"One","evidence":"Two"}}"#).unwrap();
        let goal = project.goal.unwrap();
        assert_eq!(goal.id, "g");
        assert_eq!(goal.reason.as_deref(), Some("One"));
        assert_eq!(goal.evidence.as_deref(), Some("Two"));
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
        let mut live = Streams::default();
        let frame = |revision| Frame {
            id: "m".into(),
            agent_id: "a".into(),
            revision,
            status: "running".into(),
            ..Default::default()
        };
        live.receive(Frame {
            text: "Hi".into(),
            snapshot: true,
            ..frame(1)
        });
        live.receive(Frame {
            delta: "!".into(),
            ..frame(2)
        });
        live.receive(Frame {
            delta: "duplicate".into(),
            ..frame(2)
        });
        live.receive(Frame {
            agent_id: "b".into(),
            text: "Other thread".into(),
            snapshot: true,
            ..frame(3)
        });
        live.receive(Frame {
            reasoning: "text".into(),
            snapshot: true,
            ..frame(3)
        });
        live.receive(Frame {
            delta: "gap".into(),
            ..frame(4)
        });
        assert!(live.visible(&Conversation::default()).is_none());
        assert_eq!(live.visible(&thread).unwrap().text, "Hi!");
        let other = Conversation {
            agent: Some(Item {
                id: "b".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(live.visible(&other).unwrap().text, "Other thread");
        live.receive(Frame {
            status: "discarded".into(),
            ..frame(3)
        });
        assert!(live.visible(&thread).is_none());
        assert_eq!(live.visible(&other).unwrap().text, "Other thread");
    }

    #[test]
    fn only_open_questions_and_undelivered_instructions_need_actions() {
        let chat: Conversation = serde_json::from_str(
            r#"{
          "messages":[{"attachments":[{"id":"zip","name":"paper.zip"}]}],
          "questions": [
            {"id":"1","title":"First","mode":"advisory","status":"answered","options":[]},
            {"id":"2","title":"Second","mode":"blocking","status":"open","options":["Yes"]}
          ],
          "agentInputs": [
            {"id":"a","text":"pending","status":"pending","deliveredAt":"0001-01-01"},
            {"id":"b","text":"stopped","status":"paused","deliveredAt":"2026-01-01"},
            {"id":"c","text":"waiting","status":"blocked","deliveredAt":"0001-01-01"},
            {"id":"d","text":"","status":"queued","deliveredAt":"0001-01-01",
                "attachments":[{"id":"a","name":"paper.zip"},{"id":"b","name":"readme.md"}]}
          ]
        }"#,
        )
        .unwrap();
        let questions: Vec<_> = chat.open_questions().map(|q| q.id.as_str()).collect();
        let waiting: Vec<_> = chat
            .agent_inputs
            .iter()
            .filter(|i| i.waiting())
            .map(|i| i.id.as_str())
            .collect();
        assert_eq!(questions, ["2"]);
        assert_eq!(waiting, ["a", "c", "d"]);
        let question = chat.open_questions().next().unwrap();
        assert_eq!(question.mode, "blocking");
        assert_eq!(question.title, "Second");
        assert_eq!(question.options, ["Yes"]);
        assert_eq!(chat.agent_inputs[0].label(), "pending");
        assert_eq!(chat.agent_inputs[3].label(), "paper.zip · readme.md");
        let file = &chat.messages[0].attachments[0];
        assert_eq!((file.id.as_str(), file.name.as_str()), ("zip", "paper.zip"));
    }

    #[test]
    fn history_uses_stable_cursors_and_updates_recent_rows() {
        let page = |a: usize, b: usize| {
            (a..b)
                .rev()
                .map(|v| Message {
                    id: v.to_string(),
                    ..Default::default()
                })
                .collect::<Vec<_>>()
        };
        let mut chat = Conversation::default();
        chat.replace_recent(Conversation {
            messages: page(2, 102),
            ..Default::default()
        });
        assert!(chat.more);
        assert!(chat.append_page("2", page(0, 2)));
        assert!(!chat.append_page("2", page(0, 2)));
        chat.replace_recent(Conversation {
            messages: page(4, 104),
            ..Default::default()
        });
        assert!(!chat.more);
        assert_eq!(chat.messages.len(), 104);
        assert!(
            chat.messages
                .iter()
                .rev()
                .enumerate()
                .all(|(i, m)| m.id == i.to_string())
        );
        chat.replace_recent(Conversation {
            messages: page(300, 400),
            ..Default::default()
        });
        assert_eq!(chat.messages.len(), 100);
        assert!(chat.more);
    }

    #[test]
    fn explicit_names_keep_their_spelling() {
        let mut item = Item {
            name: "New chat".into(),
            ..Default::default()
        };
        assert_eq!(item.display_name(|s| s), "Neuer Chat");
        item.chat_named = true;
        assert_eq!(item.display_name(|s| s), "New chat");
        item.name.clear();
        assert_eq!(item.display_name(|s| s), "Unbenannte Unterhaltung");
        assert_eq!(
            item.display_name(crate::translation::english),
            "Untitled conversation"
        );
        item.name = "Unterhaltungen".to_owned();
        assert_eq!(
            item.display_name(crate::translation::english),
            "Unterhaltungen"
        );
    }

    #[test]
    fn private_previews_only_allow_inert_content() {
        let file = |mime: &str| Attachment {
            id: "abc".into(),
            name: "private.png".into(),
            mime_type: mime.into(),
        };
        for private in [true, false] {
            assert_eq!(
                file("text/html; charset=utf-8").preview(private),
                Some(Preview::Text)
            );
            assert_eq!(file("image/svg+xml").preview(private), Some(Preview::Text));
            assert_eq!(
                file("image/png").preview(private),
                Some(Preview::Image("image/png"))
            );
            assert_eq!(file("application/zip").preview(private), None);
            assert_eq!(file("").preview(private), None);
            assert_eq!(
                Attachment::kind("Angebot.x84", "text/plain", private),
                Some(Preview::Gaeb)
            );
            assert_eq!(
                Attachment::kind("Angebot.x84.html", "text/html", private),
                Some(Preview::Text)
            );
        }
        let workbook = Attachment {
            name: "Tabelle.XLSX".into(),
            ..file("application/octet-stream")
        };
        assert_eq!(workbook.preview(true), None);
        assert_eq!(
            workbook.preview(false),
            Some(Preview::Office("spreadsheeteditor"))
        );
        assert_eq!(office_editor("name.xlsx.html"), None);
        assert_eq!(file("application/pdf").preview(true), None);
        assert_eq!(file("application/pdf").preview(false), Some(Preview::Pdf));
        for (name, preview) in [
            ("report.PDF", Some(Preview::Pdf)),
            ("hello.rs", Some(Preview::Text)),
            ("plan.x83", Some(Preview::Gaeb)),
            ("year.xlsx", Some(Preview::Office("spreadsheeteditor"))),
            ("drawing.svg", Some(Preview::Text)),
            ("archive.zip", None),
        ] {
            assert_eq!(Preview::workspace(name), preview);
        }
    }

    #[test]
    fn editor_stays_in_the_selected_session() {
        let editor = Editor::parse("#/editor/team?agent=work").unwrap();
        assert_eq!(
            editor
                .session_url("session", "/ide/team/session/?folder=%2Fsrc&agent=work")
                .as_deref(),
            Some("/ide/team/session/?folder=%2Fsrc&agent=work")
        );
        for path in [
            "https://example.test/",
            "//example.test/ide/team/session/",
            "/ide/other/session/",
            "/ide/team/session/../other",
            "/ide/team/session/?#bad",
        ] {
            assert!(editor.session_url("session", path).is_none());
        }
        for path in [
            "#/editor/../",
            " #/editor/x",
            "#/editor/x?agent=1&agent=2",
            "#/editor/x?agent=%20",
        ] {
            assert!(Editor::parse(path).is_none());
        }
    }

    #[test]
    fn routes_round_trip() {
        for path in ["#/projects/p", "#/projects/p?agent=a_1", "#/chats/id-2"] {
            assert_eq!(Route::parse(path).path(), path);
        }
        assert_eq!(Route::parse("#/chats/../../foreign"), Route::Home);
    }
}
