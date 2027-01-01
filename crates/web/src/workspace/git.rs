//! Manage repositories available to this chat’s SSH identity.
use super::*;
use catalog::{Catalog, Row};
use forms::{append, load, rows, text};
use settings::{connection_list, connection_row};
use std::cell::RefCell;

const SAVE: &str = "setConversationRepository";
const CONNECTIONS: &str = "gitConnections";
const LIST: &str = "gitRepositories";

struct Repositories {
    chat: String,
    pages: RefCell<Value>,
}

impl Catalog for Repositories {
    fn query(&self, search: &str, offset: u64) -> (&'static str, Value) {
        (
            LIST,
            json!({"chat":self.chat,"offset":offset,"search":search,"pages":*self.pages.borrow()}),
        )
    }

    fn page(&self, data: &Value, offset: u64) -> (Vec<Row>, Option<u64>) {
        let page = &data[LIST];
        let previous = self.pages.replace(page["pages"].clone());
        let (choices, next) = repository_page(page);
        (
            choices,
            next.filter(|_| offset == 0 || previous != page["pages"]),
        )
    }

    fn feedback(&self, data: &Value, empty: bool) -> Option<&'static str> {
        let page = &data[LIST];
        if page["incomplete"] == true {
            Some(tr("Einige Git-Anbieter sind gerade nicht erreichbar."))
        } else if page["connected"] == false {
            Some(tr(
                "Kein verbundenes Konto. Unter Einstellungen → Verbindungen kannst du ein Konto verbinden.",
            ))
        } else {
            empty.then(|| tr("Keine Treffer"))
        }
    }

    fn direct(&self, search: &str) -> Option<Row> {
        let url = search.trim();
        zentrale_engine::access::Repository::parse(url)?;
        Some(Row {
            label: url.to_owned(),
            value: json!({"manualUrl":url}),
            selected: false,
        })
    }

    fn scroll_pages(&self) -> bool {
        true
    }
}

fn repository_page(page: &Value) -> (Vec<Row>, Option<u64>) {
    let choices = rows(page, "items")
        .iter()
        .filter_map(|r| {
            zentrale_engine::access::Repository::parse(text(r, "sshUrl")).filter(|s| s.is_ssh())?;
            let visibility = if r["private"] == true {
                tr("privat")
            } else {
                tr("öffentlich")
            };
            let label = format!(
                "{}, {}, {visibility}",
                text(r, "fullName"),
                text(r, "providerName")
            );
            Some(Row {
                label,
                value: r.clone(),
                selected: false,
            })
        })
        .collect();
    let next = page["nextOffset"]
        .as_u64()
        .filter(|_| page["hasMore"] == true);
    (choices, next)
}

#[derive(Clone)]
struct Target(String);

impl Workspace {
    fn git_target(&self) -> Option<Target> {
        if self.private.is_some() {
            return None;
        }
        self.chat
            .agent
            .as_ref()
            .filter(|a| a.project_id.is_empty() && self.chat.can_write())
            .map(|a| Target(a.id.clone()))
    }

    pub(super) fn show_repositories(&mut self) {
        let Some(target) = self.git_target() else {
            return;
        };
        target.load_sources(|_, sources| {
            let title = tr("Git-Quellen");
            if sources.is_empty() {
                actions::inspect(title, tr("Diese Unterhaltung hat keine Git-Quellen."));
                return;
            }
            sources
                .iter()
                .fold(
                    Form::new(title, tr("Schließen"), "", json!({})),
                    |form, repo| form.note(text(repo, "url")),
                )
                .save();
        });
    }

    pub(super) fn attach_repository(&mut self) {
        if let Some(target) = self.git_target() {
            target.attach()
        }
    }
    pub(super) fn detach_repository(&mut self) {
        let Some(target) = self.git_target() else {
            return;
        };
        target.load_sources(Target::detach);
    }
}

impl Target {
    fn load_sources(self, open: fn(Self, &[Value])) {
        load("repositories", json!({"id":self.0}), move |data| {
            open(self, rows(&data["agent"], "repositories"));
        });
    }

    fn detach(self, repos: &[Value]) {
        let title = tr("Git-Quelle trennen");
        if repos.is_empty() {
            actions::inspect(title, tr("Diese Unterhaltung hat keine Git-Quellen."));
            return;
        }
        let options = repos
            .iter()
            .map(|repo| (text(repo, "url").to_owned(), repo["url"].clone()));
        Form::new(title, tr("Weiter"), "", json!({}))
            .compact_picker(tr("Repositories suchen"))
            .choose(tr("Repositories"), options, move |url| {
                Form::new(
                    title,
                    tr("Trennen"),
                    SAVE,
                    json!({"id":self.0,"url":url,"remove":true}),
                )
                .note(url.as_str().unwrap_or_default())
                .note(tr(
                    "Entfernt die Adresse und den von Zentrale registrierten Zugriff.",
                ))
                .save();
            });
    }

    fn attach(self) {
        let search = tr("Repositories suchen");
        let title = tr("Git-Quelle verbinden");
        let form = Form::new(title, tr("Weiter"), "", json!({})).compact_picker(search);
        Repositories {
            chat: self.0.clone(),
            pages: RefCell::default(),
        }
        .present(form, search, "", move |repo| {
            if let Some(url) = repo["manualUrl"].as_str() {
                Form::new(title, tr("Verbinden"), SAVE, json!({"id":self.0,"url":url}))
                    .note(url)
                    .note(tr(
                        "Die Zugriffsrechte für diese Adresse werden beim Git-Anbieter vergeben.",
                    ))
                    .save();
                return;
            }
            let url = text(&repo, "sshUrl");
            let mut form = Form::new(
                title,
                tr("Verbinden"),
                "attachGitRepository",
                json!({"id":self.0,"provider":repo["provider"],"repo":repo["id"]}),
            )
            .note(url)
            .check("writable", tr("Push über SSH erlauben"), false);
            if !url.starts_with("git@github.com:") {
                form = form.check(
                    "compatible",
                    tr("Kompatiblen SSH-Schlüssel verwenden"),
                    false,
                );
            }
            form.save()
        });
    }
}

pub(super) fn providers(global: bool) {
    load(CONNECTIONS, json!({"global":global}), move |data| {
        let title = if global {
            tr("Globale Git-Anbieter")
        } else {
            tr("Git-Verbindungen")
        };
        let list = connection_list(title);
        let actions = append(&list, "div", "");
        actions.set_class_name("actions");
        add_button(&actions, tr("Git-Verbindung hinzufügen"), move || {
            forms::close();
            choose_provider(global);
        });
        let connections = rows(&data, CONNECTIONS);
        if connections.is_empty() {
            append(&list, "p", tr("Noch keine Git-Verbindungen."));
        }
        for account in connections {
            let detail = [text(account, "baseUrl"), text(account, "userName")]
                .into_iter()
                .filter(|value| !value.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            let config = account.clone();
            connection_row(&list, text(account, "name"), &detail, move || {
                forms::close();
                provider_form(config.clone(), global);
            });
        }
    });
}

pub(super) fn choose_provider(global: bool) {
    let options = [
        ("GitHub", "github"),
        ("GitLab", "gitlab"),
        ("Gitea", "gitea"),
        ("Forgejo", "forgejo"),
    ]
    .map(|(name, kind)| (name.to_owned(), json!({"name":name,"kind":kind})));
    let form = Form::new(tr("Git-Verbindung hinzufügen"), tr("Weiter"), "", json!({}))
        .on_dismiss(move || return_to_list(global));
    if forms::in_settings() || forms::inline() {
        form.choose(tr("Git-Anbieter"), options, move |account| {
            provider_form(account, global)
        });
        return;
    }
    let _ = form
        .controls
        .set_attribute("data-operation", "configureGitConnection");
    form.radio_choices(
        "selection",
        tr("Git-Anbieter"),
        options
            .into_iter()
            .map(|(name, value)| (name, String::new(), value))
            .collect(),
        &Value::Null,
    )
    .show(move |mut data| provider_form(data["selection"].take(), global));
}

pub(super) fn provider_form(account: Value, global: bool) {
    let kind = text(&account, "kind");
    let existing = account["id"]
        .as_str()
        .filter(|id| id.starts_with("native-git-"));
    let base = match kind {
        "github" => "https://github.com",
        "gitlab" if text(&account, "baseUrl").is_empty() => "https://gitlab.com",
        _ => text(&account, "baseUrl"),
    };
    let title = if existing.is_some() {
        tr("Git-Verbindung bearbeiten")
    } else {
        tr("Git-Verbindung einrichten")
    };
    let mut form = Form::new(
        title,
        tr("Speichern"),
        "configureGitConnection",
        json!({"input":{"kind":kind,"id":existing,"global":global,"baseUrl":base}}),
    )
    .on_dismiss(move || return_to_list(global))
    .field("input.name", "Name", "text", text(&account, "name"));
    if kind == "github" || existing.is_some() {
        form = form.note(base);
    } else {
        form = form.field("input.baseUrl", tr("Instanz-Adresse"), "url", base);
    }
    form = form.field(
        "input.token",
        tr("Zugriffstoken"),
        if existing.is_some() {
            "password?"
        } else {
            "password"
        },
        "",
    );
    if global {
        form = form.note(tr(
            "Diese Git-Verbindung steht allen Nutzern zur Verfügung.",
        ));
    }
    if let Some(id) = existing {
        let id = id.to_owned();
        let name = text(&account, "name").to_owned();
        form = form.secondary(tr("Verbindung trennen"), move || {
            Form::new(
                tr("Git-Verbindung trennen?"),
                tr("Trennen"),
                "disconnectGitConnection",
                json!({"id":id}),
            )
            .note(&name)
            .show(move |_| return_to_list(global));
        });
    }
    form.show(move |_| return_to_list(global));
}

fn return_to_list(global: bool) {
    if forms::return_to_list() {
        providers(global)
    }
}
