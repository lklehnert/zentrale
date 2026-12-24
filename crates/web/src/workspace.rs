use crate::conversation::*;
use gpui::{App, Context, ScrollHandle, SharedString, Window, div, prelude::*, px, rgb};
use serde_json::{Value, json};
use std::borrow::Cow;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(raw_module = "./host.js")]
extern "C" {
    fn connect(callback: &Closure<dyn FnMut(String, String)>);
    fn watch(slot: &str, query: &str, variables: &str);
    fn mutate(query: &str, variables: &str);
    fn navigate(path: &str);
    fn editor(agent: &str, left: f32, right: f32);
    fn compose(queue: bool);
    fn download(agent: &str, file: &str);
}

const INDEX: &str = "{ projects(limit:500){ id name archived }
    pinned:shortChats(limit:100,offset:0,pinned:true){ id name status }
    chats:shortChats(limit:100,offset:0,pinned:false){ id name status } }";
const PROJECT: &str = "query($project:String!, $agent:String) {
    conversationBootstrap(projectId:$project,agentId:$agent) {
      project { id name archived } agents { id name status role }
      agent { id name status role error } agentRunState { phase }
      messages { id role content toolName attachments {id name} } goal { objective status }
      questions { id title options mode status }
      agentInputs { id text status deliveredAt }
    }}";
const CHAT: &str = "query($id:String!) {
    agent(id:$id){ id name status role error } agentRunState(agentId:$id){ phase }
    questions(agentId:$id,limit:500){ id title options mode status }
    agentInputs(agentId:$id){ id text status deliveredAt }
    messages:recentMessages(agentId:$id){ id role content toolName attachments {id name} }}";
const CANCEL: &str = "mutation($agentId:String!,$id:String!){cancelInput(agentId:$agentId,id:$id)}";
const ANSWER: &str = "mutation($id:String!,$text:String!,$status:String!){
    answerQuestion(id:$id,answer:$text,status:$status)}";
const SUBMIT: &str = "mutation($agentId:String!,$id:String!,$text:String!,$mode:String!){
    submitInput(agentId:$agentId,id:$id,text:$text,mode:$mode){id}}";
const STOP: &str = "mutation($agentId:String!){stopAgent(agentId:$agentId)}";
const RESUME: &str = "mutation($agentId:String!){resumeInputs(agentId:$agentId)}";

const BONE: u32 = 0xfafbf9;
const INK: u32 = 0x172924;
const MUTED: u32 = 0x62736e;
const LINE: u32 = 0xdce3df;
const TEAL: u32 = 0x006854;
const TINT: u32 = 0xd9eee7;
const WHITE: u32 = 0xffffff;
const SIDE: f32 = 264.;

#[derive(Default)]
struct Workspace {
    route: Route,
    index: Index,
    chat: Conversation,
    replying: Option<String>,
    live: Option<Frame>,
    error: Option<String>,
    offline: bool,
    busy: bool,
    menu: bool,
    scroll: ScrollHandle,
}

impl Workspace {
    fn receive(&mut self, kind: &str, data: &str) -> serde_json::Result<()> {
        let follow = self.scroll.max_offset().y + self.scroll.offset().y < px(40.);
        match kind {
            "route" => {
                self.route = Route::parse(data);
                self.chat = Conversation::default();
                self.replying = None;
                self.error = None;
                self.live = None;
                self.menu = false;
                self.scroll = ScrollHandle::default();
                match &self.route {
                    Route::Home => watch("conversation", "", "{}"),
                    Route::Chat(id) => watch("conversation", CHAT, &json!({"id":id}).to_string()),
                    Route::Project(project, agent) => watch(
                        "conversation",
                        PROJECT,
                        &json!({"project":project,"agent":agent}).to_string(),
                    ),
                }
            }
            "index" => self.index = serde_json::from_str(data)?,
            "conversation" => {
                let mut value: Value = serde_json::from_str(data)?;
                let body = value
                    .get_mut("conversationBootstrap")
                    .map(Value::take)
                    .unwrap_or(value);
                let chat: Conversation = serde_json::from_value(body)?;
                if self.live.as_ref().is_some_and(|frame| {
                    chat.messages.iter().any(|m| m.id == frame.id)
                        || chat.agent.as_ref().map(|a| &a.id) != Some(&frame.agent_id)
                }) {
                    self.live = None;
                }
                if !chat
                    .open_questions()
                    .any(|q| Some(&q.id) == self.replying.as_ref())
                {
                    self.replying = None;
                }
                self.chat = chat;
            }
            "frame" => self
                .chat
                .receive(&mut self.live, serde_json::from_str(data)?),
            "reset" => self.live = None,
            "offline" => {
                self.offline = true;
                self.live = None;
            }
            "connected" => self.offline = false,
            "send" => {
                let args: Value = serde_json::from_str(data)?;
                if let Some(question) = self.replying.clone() {
                    if args["agentId"] == format!("answer/{question}") {
                        self.answer(&question, args["text"].as_str().unwrap_or_default());
                    }
                } else if self
                    .chat
                    .agent
                    .as_ref()
                    .is_some_and(|agent| args["agentId"] == agent.id)
                {
                    self.request(SUBMIT, data);
                }
            }
            "done" => {
                self.busy = false;
                self.error = None;
                let result: Value = serde_json::from_str(data)?;
                if let Some(id) = result["createShortChat"]["id"].as_str() {
                    navigate(&Route::Chat(id.into()).path());
                } else if let Some(task) = result.get("createAgent") {
                    let agent: Item = serde_json::from_value(task.clone())?;
                    if let Some(project) = task["projectId"].as_str() {
                        navigate(&Route::Project(project.into(), agent.id).path());
                    }
                }
            }
            "error" | "failed" => {
                if kind == "failed" {
                    self.busy = false;
                }
                self.error = Some(data.into());
            }
            _ => {}
        }
        if follow && matches!(kind, "frame" | "conversation") {
            self.scroll.scroll_to_bottom();
        }
        Ok(())
    }

    fn request(&mut self, query: &str, args: &str) {
        if self.busy || self.offline {
            return;
        }
        self.busy = true;
        self.error = None;
        mutate(query, args);
    }

    fn classic(&self) {
        navigate(&format!("/{}", self.route.path()));
    }

    fn answer(&mut self, id: &str, text: &str) {
        let status = if text.is_empty() {
            "dismissed"
        } else {
            "answered"
        };
        let args = json!({"id": id, "text": text, "status": status});
        self.request(ANSWER, &args.to_string());
    }

    fn new_chat(&mut self) {
        self.request("mutation {createShortChat {id}}", "{}");
    }

    fn new_task(&mut self) {
        if let Route::Project(project, _) = &self.route {
            let args = json!({"project":project}).to_string();
            self.request(r#"mutation($project:String!){createAgent(projectId:$project,name:"Neue Unterhaltung"){id projectId}}"#, &args);
        }
    }

    fn question(&self, question: &Question, cx: &mut Context<Self>) -> impl IntoElement {
        let id = question.id.clone();
        let mut card =
            div()
                .id(SharedString::from(id.clone()))
                .flex()
                .flex_col()
                .gap_2()
                .flex_shrink_0()
                .p_4()
                .rounded_lg()
                .bg(rgb(TINT))
                .child(div().text_sm().text_color(rgb(TEAL)).child(
                    if question.mode == "advisory" {
                        "Rückfrage · Arbeit läuft weiter"
                    } else {
                        "Antwort erforderlich"
                    },
                ))
                .child(question.title.clone());
        for option in &question.options {
            let (id, value) = (id.clone(), option.clone());
            card = card.child(button(value.clone(), false, cx, move |this| {
                this.answer(&id, &value)
            }));
        }
        let reply = id.clone();
        card.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(button("Eigene Antwort", true, cx, move |this| {
                    this.replying = Some(reply.clone())
                }))
                .child(button("Verwerfen", false, cx, move |this| {
                    this.answer(&id, "")
                })),
        )
    }

    fn row(&self, item: &Item, route: Route, cx: &mut Context<Self>) -> impl IntoElement {
        let active = route == self.route;
        let path = route.path();
        div()
            .id(SharedString::from(path.clone()))
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded_md()
            .cursor_pointer()
            .flex_shrink_0()
            .bg(rgb(if active { TINT } else { 0xf0f3f0 }))
            .hover(|s| s.bg(rgb(0xe0e9e5)))
            .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(rgb(
                match item.status.as_str() {
                    "running" | "waiting" => 0x079777,
                    "error" => 0xbb5036,
                    _ if active => TEAL,
                    _ => 0xb5c3be,
                },
            )))
            .child(
                div()
                    .text_ellipsis()
                    .overflow_hidden()
                    .child(item.name.clone()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = false;
                navigate(&path);
                cx.notify()
            }))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("navigation")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_1();
        for (label, items, projects) in [
            ("Angeheftet", &self.index.pinned, false),
            ("Projekte", &self.index.projects, true),
            ("Kurzchats", &self.index.chats, false),
        ] {
            if items.is_empty() {
                continue;
            }
            list = list.child(section(label));
            for item in items.iter().filter(|i| !i.archived) {
                let route = if projects {
                    Route::Project(item.id.clone(), String::new())
                } else {
                    Route::Chat(item.id.clone())
                };
                list = list.child(self.row(item, route, cx));
                if projects && matches!(&self.route,Route::Project(id,_) if *id==item.id) {
                    for agent in self.chat.agents.iter().filter(|a| a.role == "main") {
                        list = list.child(div().pl_4().child(self.row(
                            agent,
                            Route::Project(item.id.clone(), agent.id.clone()),
                            cx,
                        )));
                    }
                }
            }
        }
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(SIDE))
            .h_full()
            .bg(rgb(0xf0f3f0))
            .p_3()
            .gap_2()
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .child(
                        div()
                            .bg(rgb(TEAL))
                            .text_color(rgb(WHITE))
                            .text_lg()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .child("Z"),
                    )
                    .child(div().text_xl().child("Zentrale")),
            )
            .child(button("+  Neuer Chat", true, cx, Self::new_chat))
            .when(
                self.chat.project.as_ref().is_some_and(|p| !p.archived),
                |d| d.child(button("+  Projektaufgabe", false, cx, Self::new_task)),
            )
            .child(list)
            .child(button("Alle Funktionen", false, cx, |this| this.classic()))
    }
}

fn section(label: &'static str) -> impl IntoElement {
    div()
        .mt_4()
        .px_3()
        .py_1()
        .text_xs()
        .text_color(rgb(MUTED))
        .child(label.to_uppercase())
}

fn button(
    label: impl Into<SharedString>,
    primary: bool,
    cx: &mut Context<Workspace>,
    click: impl Fn(&mut Workspace) + 'static,
) -> impl IntoElement {
    let label = label.into();
    div()
        .id(label.clone())
        .max_w_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .px_3()
        .py_2()
        .text_sm()
        .flex_shrink_0()
        .bg(rgb(if primary { TEAL } else { WHITE }))
        .text_color(rgb(if primary { WHITE } else { INK }))
        .border_1()
        .border_color(rgb(if primary { TEAL } else { LINE }))
        .hover(move |style| style.bg(rgb(if primary { 0x005143 } else { TINT })))
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            click(this);
            cx.notify()
        }))
}

fn message(name: &str, text: &str, user: bool) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .flex_shrink_0()
        .rounded_lg()
        .p_4()
        .bg(rgb(if user { 0xebf3ef } else { BONE }))
        .child(div().text_xs().text_color(rgb(TEAL)).child(name.to_owned()))
        .child(div().line_height(px(24.)).child(text.to_owned()))
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = window.viewport_size().width < px(740.);
        let sidebar = !narrow || self.menu;
        let agent = self.chat.agent.as_ref();
        let id = agent.map(|a| a.id.as_str()).unwrap_or("");
        let archived = self.chat.project.as_ref().is_some_and(|p| p.archived);
        let writable = !archived && agent.is_some_and(|a| a.role == "main");
        let reply = self
            .chat
            .open_questions()
            .find(|q| Some(&q.id) == self.replying.as_ref());
        let queue = !narrow && reply.is_none() && agent.is_some_and(|a| a.status == "running");
        let mut title = agent
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "Unterhaltungen".into());
        if let Some(p) = &self.chat.project {
            title = format!("{}  /  {title}", p.name);
        }
        let mut header = div()
            .flex()
            .items_center()
            .h(px(68.))
            .flex_shrink_0()
            .gap_3()
            .px_4()
            .bg(rgb(WHITE))
            .border_b_1()
            .border_color(rgb(LINE));
        if narrow {
            header = header.child(button("Menü", false, cx, |this| this.menu = !this.menu));
        }
        header = header.child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .text_lg()
                .child(title),
        );
        if let Some(a) = agent {
            let action = match a.status.as_str() {
                "running" | "waiting" => Some(("Stoppen", STOP)),
                "stopped" | "error" | "interrupted" => Some(("Fortsetzen", RESUME)),
                _ => None,
            };
            if let Some((label, query)) = action.filter(|_| writable) {
                let args = json!({"agentId":id}).to_string();
                header = header.child(button(label, false, cx, move |this| {
                    this.request(query, &args)
                }));
            }
        }
        header = header.child(button("Öffnen", false, cx, |this| this.classic()));
        let mut area = div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .min_w_0()
            .child(header);
        if self.offline || self.error.is_some() {
            area = area.child(
                div()
                    .bg(rgb(0xffeed9))
                    .px_5()
                    .py_3()
                    .child(if self.offline {
                        "Verbindung unterbrochen. Neuer Versuch läuft …".into()
                    } else {
                        self.error.clone().unwrap_or_default()
                    }),
            );
        }
        if let Some(goal) = &self.chat.goal {
            area = area.child(
                div()
                    .px_5()
                    .py_3()
                    .bg(rgb(TINT))
                    .text_sm()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(format!("Ziel · {}   {}", goal.status, goal.objective)),
            );
        }
        let mut history = div()
            .id("transcript")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(if narrow { px(8.) } else { px(32.) })
            .py_4()
            .gap_2();
        if self.chat.messages.is_empty() && self.live.is_none() {
            let welcome = self.route == Route::Home;
            let info = if welcome {
                "Wähle ein Projekt oder einen Kurzchat aus dem Menü."
            } else if writable {
                "Schreibe die erste Nachricht."
            } else if archived {
                "Dieses Projekt ist archiviert."
            } else if self.chat.project.is_some() {
                "Dieses Projekt hat noch keine Unterhaltung."
            } else {
                "Unterhaltung wird geladen …"
            };
            history = history.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .gap_4()
                    .child(div().text_2xl().child(if welcome {
                        "Womit möchtest du anfangen?"
                    } else {
                        "Zentrale"
                    }))
                    .child(div().text_color(rgb(MUTED)).child(info))
                    .when(welcome, |d| {
                        d.child(button("Neuen Kurzchat starten", true, cx, Self::new_chat))
                    })
                    .when(
                        !archived && agent.is_none() && self.chat.project.is_some(),
                        |d| d.child(button("Projektaufgabe anlegen", true, cx, Self::new_task)),
                    ),
            );
        }
        for m in &self.chat.messages {
            match m.role.as_str() {
                "user" => history = history.child(message("Du", &m.content, true)),
                "assistant" => history = history.child(message("Zentrale", &m.content, false)),
                "tool" => {
                    history =
                        history.child(div().px_4().py_1().text_sm().text_color(rgb(MUTED)).child(
                            format!(
                                "›  {}",
                                m.tool_name
                                    .as_deref()
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or("Werkzeug")
                            ),
                        ))
                }
                _ => {}
            }
            for file in &m.attachments {
                let (owner, key) = (id.to_string(), file.id.clone());
                history = history.child(
                    div()
                        .id(SharedString::from(format!("{}/{key}", m.id)))
                        .child(button(
                            format!("Download · {}", file.name),
                            false,
                            cx,
                            move |_| download(&owner, &key),
                        )),
                );
            }
        }
        if let Some(frame) = &self.live {
            history = history.child(message("Zentrale", &frame.text, false));
        }
        if let Some(e) = agent
            .and_then(|a| a.error.as_ref())
            .filter(|s| !s.is_empty())
        {
            history = history.child(div().px_4().text_color(rgb(0xad402b)).child(e.clone()));
        }
        if writable {
            for input in self.chat.agent_inputs.iter().filter(|i| i.waiting()) {
                let args = json!({"agentId":id, "id":input.id}).to_string();
                history = history.child(
                    div()
                        .id(SharedString::from(input.id.clone()))
                        .flex()
                        .gap_2()
                        .items_center()
                        .p_2()
                        .bg(rgb(TINT))
                        .flex_shrink_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(format!("Wartet · {}", input.text)),
                        )
                        .child(button("Entfernen", false, cx, move |this| {
                            this.request(CANCEL, &args)
                        })),
                );
            }
            for question in self.chat.open_questions() {
                history = history.child(self.question(question, cx));
            }
        }
        area = area.child(history);
        let wide_sidebar = if sidebar { SIDE } else { 0. };
        let show_editor = writable && !(narrow && sidebar);
        let target = reply.map(|q| format!("answer/{}", q.id));
        editor(
            if show_editor {
                target.as_deref().unwrap_or(id)
            } else {
                ""
            },
            wide_sidebar + 22.,
            if queue { 226. } else { 118. },
        );
        if show_editor {
            let phase = self
                .chat
                .agent_run_state
                .as_ref()
                .map(|r| r.phase.as_str())
                .unwrap_or("");
            let status = match phase {
                "retrying_turn" => "Unterbrochen · neuer Versuch folgt automatisch",
                "waiting_pool" => "Wartet auf einen freien Rechner",
                _ if agent.is_some_and(|a| a.status == "running") => "Zentrale arbeitet …",
                _ => "",
            };
            let hint = div().mx_4().py_1().text_sm().text_color(rgb(MUTED));
            let hint = if let Some(q) = reply {
                hint.flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(q.title.clone()),
                    )
                    .child(button("Zur Nachricht", false, cx, |this| {
                        this.replying = None
                    }))
            } else {
                hint.child(status)
            };
            area = area.child(hint).child(
                div()
                    .h(px(74.))
                    .mx_4()
                    .mb_4()
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .items_center()
                    .bg(rgb(WHITE))
                    .border_1()
                    .border_color(rgb(LINE))
                    .rounded_lg()
                    .px_3()
                    .gap_2()
                    .when(queue, |d| {
                        d.child(button("Einreihen", false, cx, |_| compose(true)))
                    })
                    .child(button(
                        if self.busy { "…" } else { "Senden" },
                        true,
                        cx,
                        |_| compose(false),
                    )),
            );
        }
        div()
            .size_full()
            .flex()
            .font_family("Ubuntu")
            .text_size(px(15.))
            .text_color(rgb(INK))
            .bg(rgb(BONE))
            .when(sidebar, |root| root.child(self.sidebar(cx)))
            .when(narrow && self.menu, |root| {
                root.child(
                    div()
                        .p_3()
                        .child(button("Zurück", false, cx, |this| this.menu = false)),
                )
            })
            .when(!(narrow && self.menu), |root| root.child(area))
    }
}

#[wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    gpui_platform::single_threaded_web().run(|cx: &mut App| {
        cx.text_system()
            .add_fonts(vec![Cow::Borrowed(
                include_bytes!("../Ubuntu-Regular.ttf").as_slice(),
            )])
            .expect("embedded Ubuntu font");
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| {
                let entity = cx.weak_entity();
                let mut app = cx.to_async();
                let callback = Closure::wrap(Box::new(move |kind: String, data: String| {
                    let _ = entity.update(&mut app, |this: &mut Workspace, cx| {
                        if let Err(e) = this.receive(&kind, &data) {
                            this.error = Some(e.to_string())
                        }
                        cx.notify();
                    });
                }) as Box<dyn FnMut(String, String)>);
                connect(&callback);
                callback.forget();
                watch("index", INDEX, "{}");
                Workspace::default()
            })
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
