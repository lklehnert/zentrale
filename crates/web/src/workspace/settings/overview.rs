//! Shared connection lists and the live account directory.
use super::*;
use forms::append;
use std::rc::Rc;
use web_sys::Element;

struct Section {
    status: Element,
    body: Element,
}

pub(in crate::workspace) fn open() {
    let title = tr("Benutzer");
    let host = Form::new(title, tr("Schließen"), "", json!({}))
        .settings_page()
        .preview("div");
    let root = append(&host, "section", "");
    root.set_class_name("settings-overview");
    root.set_attribute("aria-label", title).unwrap();
    Rc::new(Section {
        status: append(&root, "div", tr("Wird geladen …")),
        body: append(&root, "div", ""),
    })
    .load()
}

pub(in crate::workspace) fn connection_list(title: &'static str) -> Element {
    let root = Form::new(title, tr("Schließen"), "", json!({}))
        .settings_page()
        .preview("div");
    root.set_class_name("preview connection-list");
    root
}

pub(in crate::workspace) fn connection_row(
    list: &Element,
    title: &str,
    detail: &str,
    open: impl Fn() + 'static,
) -> Element {
    let item = append(list, "article", "");
    item.set_class_name("connection-row");
    let header = append(&item, "header", "");
    let name = append(&header, "div", "");
    append(&name, "h2", title);
    if !detail.is_empty() {
        append(&name, "small", detail);
    }
    let actions = append(&header, "div", "");
    actions.set_class_name("connection-row-actions");
    let button = menu::button(&actions, "", open);
    let _ = button.set_attribute("data-variant", "quiet");
    let edit = tr("Bearbeiten");
    form_icon(&button, Glyph::Pencil, edit, &format!("{edit}, {title}"));
    actions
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
        crate::watch::live("users", json!({}), move |data, error| {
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
                _ => unreachable!(),
            }
        });
        let body = &self.body;
        body.set_text_content(None);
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
}
