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
    let (name, actions) = list_row(list);
    append(&name, "strong", title);
    if !detail.is_empty() {
        append(&name, "small", detail);
    }
    let edit = tr("Bearbeiten");
    row_icon(
        &actions,
        Glyph::Pencil,
        edit,
        &format!("{edit}, {title}"),
        open,
    );
    actions
}

pub(in crate::workspace) fn list_row(list: &Element) -> (Element, Element) {
    let item = append(list, "article", "");
    item.set_class_name("connection-row");
    let header = append(&item, "header", "");
    let name = append(&header, "div", "");
    name.set_class_name("row-description");
    let actions = append(&header, "div", "");
    actions.set_class_name("connection-row-actions");
    (name, actions)
}

pub(super) fn row_icon(
    actions: &Element,
    glyph: Glyph,
    title: &str,
    label: &str,
    open: impl Fn() + 'static,
) {
    let button = menu::button(actions, "", open);
    let _ = button.set_attribute("data-variant", "quiet");
    form_icon(&button, glyph, title, label);
}

fn edit(user: Value) {
    forms::close();
    load("status", json!({}), move |data| {
        account(user, data["status"]["oidc"] == true)
    });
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
        let body = &self.body;
        body.set_text_content(None);
        let create = || edit(json!({"role":"user","monthlyTokenLimit":0,"monthlyCostLimit":0}));
        if forms::in_settings() {
            let caption = tr("Benutzer hinzufügen");
            let action = Form::button(body, caption, create);
            style_add_button(&action, caption);
        } else {
            add_button(body, tr("Benutzer hinzufügen"), create);
        }
        for user in rows(&data, "users") {
            let status = if user["disabled"] == true {
                tr("Deaktiviert")
            } else if user["role"] == "admin" {
                "Admin"
            } else {
                tr("Benutzer")
            };
            let name = text(user, "name");
            let username = text(user, "username");
            let user_data = user.clone();
            let actions =
                connection_row(body, name, &format!("@{username} · {status}"), move || {
                    edit(user_data.clone());
                });
            if user["role"] != "admin" {
                let user_data = user.clone();
                let title = tr("Maschinenfreigaben");
                row_icon(
                    &actions,
                    Glyph::Server,
                    title,
                    &format!("{title}, {name}"),
                    move || {
                        forms::close();
                        grants(user_data.clone());
                    },
                );
            }
        }
    }
}
