//! Settings panels subscribe only to their own public summary.
use super::*;
use forms::append;
use std::rc::Rc;
use web_sys::Element;

struct Section {
    key: String,
    query: &'static str,
    status: Element,
    body: Element,
}

pub(in crate::workspace) fn open(key: &str) {
    let (title, query) = match key {
        "accounts" => (tr("Benutzer"), "users"),
        "git" => (tr("Git-Verbindungen"), git::CONNECTIONS),
        _ => return,
    };
    let host = Form::new(title, tr("Schließen"), "", json!({})).preview("div");
    let root = append(&host, "section", "");
    root.set_class_name("settings-overview");
    root.set_attribute("aria-label", title).unwrap();
    Rc::new(Section {
        key: key.into(),
        query,
        status: append(&root, "div", tr("Wird geladen …")),
        body: append(&root, "div", ""),
    })
    .load()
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
        crate::watch::live(self.query, json!({}), move |data, error| {
            section.render(data, error)
        });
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
        let open: Open = Rc::new(|mode, value| {
            forms::close();
            match mode {
                "user" => load("status", json!({}), move |data| {
                    account(value, data["status"]["oidc"] == true)
                }),
                "grants" => grants(value),
                "git-connect" | "git-configure" => git::connect(value, mode == "git-configure"),
                "git-disconnect" => Form::new(
                    tr("Git-Verbindung trennen?"),
                    tr("Trennen"),
                    "disconnectGitConnection",
                    json!({"id":value["id"]}),
                )
                .note(&git::label(&value))
                .save(),
                _ => unreachable!(),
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
            "git" => {
                let grid = append(body, "div", "");
                grid.set_class_name("settings-grid");
                for account in rows(&data, "gitConnections") {
                    connection(&grid, account, &open)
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
            _ => unreachable!(),
        }
    }
}

fn connection(parent: &Element, item: &Value, open: &Open) {
    let card = append(parent, "article", "");
    let header = row(&card);
    let name = {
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
    append(&header, "h3", &name);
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
    if renew {
        let warning = tr(
            "Für Änderungen an GitHub-Actions-Workflows bitte die GitHub-Verbindung erneut autorisieren.",
        );
        append(&card, "p", warning)
            .set_attribute("role", "alert")
            .unwrap();
    }
    let buttons = row(&card);
    let value = item.clone();
    if !connected || renew {
        action(
            &buttons,
            if renew { sign_in } else { tr("Verbinden") },
            open,
            "git-connect",
            &value,
        );
    }
    let mut actions = vec![(tr("OAuth-App konfigurieren"), "git-configure")];
    if connected {
        actions.push((sign_in, "git-connect"));
        actions.push((tr("Trennen"), "git-disconnect"));
    }
    let edit = open.clone();
    menu::actions(
        &buttons,
        &name,
        &actions.iter().map(|a| a.0).collect::<Vec<_>>(),
        move |i| edit(actions[i].1, value.clone()),
    );
}
