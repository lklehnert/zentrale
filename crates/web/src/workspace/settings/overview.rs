//! The same view is mounted in a GPUI panel or on the settings page.
//! Every section subscribes only to its own public summary.
use super::*;
use forms::append;
use std::rc::Rc;
use web_sys::{Element, js_sys::Function};

const ACCOUNTS: &str = "{users{id username name role disabled monthlyTokenLimit monthlyCostLimit}}";

#[wasm_bindgen]
pub struct SettingsView(Rc<Section>);

struct Section {
    key: String,
    query: &'static str,
    read: Option<Function>,
    edit: Option<Function>,
    status: Element,
    body: Element,
}

pub(in crate::workspace) fn open(key: &str) {
    let title = match key {
        "accounts" => tr("Benutzer"),
        "git" => tr("Git-Verbindungen"),
        _ => return,
    };
    let host = Form::new(title, tr("Schließen"), "", json!({})).preview("div");
    let _ = SettingsView::new(host, None, key, None);
}

#[wasm_bindgen]
impl SettingsView {
    #[wasm_bindgen(constructor)]
    pub fn new(
        host: Element,
        read: Option<Function>,
        key: &str,
        edit: Option<Function>,
    ) -> Result<Self, JsValue> {
        let (title, query, note) = match key {
            "accounts" => (tr("Benutzer"), ACCOUNTS, ""),
            "identity" => (
                tr("Standard-Identität für Commits"),
                forms::account::IDENTITY,
                "",
            ),
            "git" => (
                tr("Git-Verbindungen"),
                git::CONNECTIONS,
                tr(
                    "Repositories auswählen oder erstellen. Die Zentrale verwaltet den passenden Deploy-Key automatisch.",
                ),
            ),
            "hf" => (
                "Hugging Face",
                "{huggingFaceConnection{connected userName authMode oauthConfigured}}",
                tr("Datensätze für Agenten freigeben."),
            ),
            "web" => (
                tr("Websuche und Seitenabruf"),
                "{webSettings{provider}}",
                tr(
                    "Ein fest gewählter Dienst ersetzt ab der nächsten Nachricht die Websuche des Modells. Bei Fehlern findet kein Anbieterwechsel statt.",
                ),
            ),
            "mail" => (
                tr("Chats per E-Mail"),
                "{shortChatEmailSettings{enabled}}",
                tr(
                    "E-Mails zugelassener Absender starten einen regulären Chat. Der Verlauf wird im zugeordneten Konto gespeichert. Antworten und bereitgestellte Dateien gehen an die Absenderadresse.",
                ),
            ),
            _ => return Err("Unknown settings section".into()),
        };
        host.set_text_content(None);
        let root = append(&host, "section", "");
        root.set_class_name("settings-overview");
        root.set_attribute("aria-label", title)?;
        if edit.is_some() {
            let id = if key == "identity" {
                "commit-identity-title".to_owned()
            } else {
                format!("settings-{key}-title")
            };
            append(&root, "h2", title).set_id(&id);
            root.set_attribute("aria-labelledby", &id)?;
        }
        if !note.is_empty() {
            append(&root, "p", note);
        }
        let status = append(&root, "div", tr("Wird geladen …"));
        let body = append(&root, "div", "");
        let section = Rc::new(Section {
            key: key.into(),
            query,
            read,
            edit,
            status,
            body,
        });
        section.load();
        Ok(Self(section))
    }

    pub fn update(&self, data: &str, error: &str) {
        self.0
            .render(serde_json::from_str(data).unwrap_or_default(), error)
    }
}

fn row(parent: &Element) -> Element {
    let el = append(parent, "div", "");
    el.set_class_name("settings-row");
    el
}
type Open = Rc<dyn Fn(&str, Value)>;
fn action(parent: &Element, title: &str, open: &Open, mode: &'static str, value: &Value) {
    let (open, value) = (open.clone(), value.clone());
    menu::button(parent, title, move || open(mode, value.clone()));
}

impl Section {
    fn load(self: &Rc<Self>) {
        let section = self.clone();
        crate::watch::live(
            self.read.as_ref(),
            self.query,
            json!({}),
            move |data, error| section.render(data, error),
        );
    }

    fn render(self: &Rc<Self>, data: Value, error: &str) {
        self.status.set_text_content(None);
        if !error.is_empty() {
            let status = append(&self.status, "p", error);
            status.set_attribute("role", "alert").unwrap();
            let retry = Rc::downgrade(self);
            menu::button(&self.status, tr("Erneut versuchen"), move || {
                if let Some(section) = retry.upgrade() {
                    section.load();
                }
            });
            return;
        }
        let edit = self.edit.clone();
        let open: Open = Rc::new(move |mode, value| {
            if let Some(f) = &edit {
                let _ = f.call1(
                    &JsValue::NULL,
                    &json!({"mode":mode,"value":value}).to_string().into(),
                );
            } else {
                forms::close();
                let _ = super::super::dialog(mode, value);
            }
        });
        let body = &self.body;
        body.set_text_content(None);
        match self.key.as_str() {
            "accounts" => {
                action(
                    body,
                    tr("Benutzer hinzufügen"),
                    &open,
                    "user",
                    &json!({"role":"user","monthlyTokenLimit":0,"monthlyCostLimit":0}),
                );
                for user in rows(&data, "users") {
                    let line = row(body);
                    let status = if user["disabled"] == true {
                        tr("Deaktiviert")
                    } else if user["role"] == "admin" {
                        "Admin"
                    } else {
                        tr("Benutzer")
                    };
                    let click = open.clone();
                    let value = user.clone();
                    let button = menu::button(&line, text(user, "name"), move || {
                        click("user", value.clone())
                    });
                    append(&button, "span", &format!("@{}", text(user, "username")));
                    append(&button, "small", status);
                    if user["role"] != "admin" {
                        action(&line, tr("Maschinenfreigaben"), &open, "grants", user)
                    }
                }
            }
            "identity" => {
                let identity = &data["commitIdentity"];
                let line = row(body);
                let name = text(identity, "name");
                let info = append(&line, "div", "");
                append(
                    &info,
                    "p",
                    if name.is_empty() {
                        tr("Noch nicht festgelegt")
                    } else {
                        name
                    },
                );
                append(&info, "p", text(identity, "email"));
                action(&line, tr("Bearbeiten"), &open, "identity", identity);
            }
            "git" => {
                let grid = append(body, "div", "");
                grid.set_class_name("settings-grid");
                for account in rows(&data, "gitConnections") {
                    connection(&grid, account, &open, false)
                }
                let buttons = row(body);
                for name in ["Gitea", "Forgejo"] {
                    let title = tr("{name} hinzufügen").replace("{name}", name);
                    action(
                        &buttons,
                        &title,
                        &open,
                        "git-connect",
                        &json!({"kind":name.to_ascii_lowercase()}),
                    );
                }
            }
            "hf" => {
                if data["huggingFaceConnection"].is_object() {
                    connection(body, &data["huggingFaceConnection"], &open, true)
                }
            }
            "mail" | "web" => {
                let line = row(body);
                let (title, mode, status) = if self.key == "mail" {
                    (
                        tr("Mailbox konfigurieren"),
                        "mail",
                        if data["shortChatEmailSettings"]["enabled"] == true {
                            tr("Aktiv")
                        } else {
                            tr("Deaktiviert")
                        },
                    )
                } else {
                    (
                        tr("Websuche konfigurieren"),
                        "web",
                        match text(&data["webSettings"], "provider") {
                            "parallel" => "Parallel · EU",
                            "tinfoil" => "Tinfoil · TEE",
                            _ => tr("Automatisch"),
                        },
                    )
                };
                action(&line, title, &open, mode, &Value::Null);
                append(&line, "small", status);
            }
            _ => unreachable!(),
        }
    }
}

fn connection(parent: &Element, item: &Value, open: &Open, hf: bool) {
    let card = append(parent, "article", "");
    let header = row(&card);
    let name = if hf {
        "Hugging Face".to_owned()
    } else {
        let name = match text(item, "kind") {
            "github" => "GitHub",
            "gitlab" => "GitLab",
            _ => text(item, "name"),
        };
        let url = web_sys::Url::new(text(item, "baseUrl")).ok();
        if let Some(url) = url.filter(|_| matches!(text(item, "kind"), "gitea" | "forgejo")) {
            format!("{name} · {}", url.host())
        } else {
            name.to_owned()
        }
    };
    if !hf {
        append(&header, "h3", &name);
    }
    let connected = item["connected"] == true;
    let renew = item["reauthorizationRequired"] == true;
    let sign_in = tr("Erneut anmelden");
    let status = if renew {
        sign_in
    } else if connected {
        tr("Verbunden")
    } else {
        tr("Nicht verbunden")
    };
    append(&header, "small", status);
    append(
        &card,
        "p",
        if connected {
            text(item, "userName")
        } else {
            text(item, "baseUrl")
        },
    );
    if hf && connected && item["authMode"] == "oauth" {
        append(&card, "p", tr("Über OAuth verbunden"));
    }
    if renew {
        let warning = tr(
            "Für Änderungen an GitHub-Actions-Workflows bitte die GitHub-Verbindung erneut autorisieren.",
        );
        append(&card, "p", warning)
            .set_attribute("role", "alert")
            .unwrap();
    }
    let buttons = row(&card);
    let value = if hf { Value::Null } else { item.clone() };
    if hf || !connected || renew {
        let title = if renew {
            sign_in
        } else if connected {
            tr("Verwalten")
        } else {
            tr("Verbinden")
        };
        let mode = if !hf {
            "git-connect"
        } else if item["oauthConfigured"] == true {
            "hf-oauth"
        } else {
            "hf-token"
        };
        action(&buttons, title, open, mode, &value);
    }
    let mut actions = vec![(
        tr("OAuth-App konfigurieren"),
        if hf { "hf-configure" } else { "git-configure" },
    )];
    if hf {
        actions.push((
            if connected {
                tr("Token ersetzen")
            } else {
                tr("Mit Token verbinden")
            },
            "hf-token",
        ));
    } else if connected {
        actions.push((sign_in, "git-connect"))
    }
    if connected {
        actions.push((
            tr("Trennen"),
            if hf {
                "hf-disconnect"
            } else {
                "git-disconnect"
            },
        ));
    }
    let edit = open.clone();
    menu::actions(
        &buttons,
        &name,
        &actions.iter().map(|a| a.0).collect::<Vec<_>>(),
        move |i| edit(actions[i].1, value.clone()),
    );
}
