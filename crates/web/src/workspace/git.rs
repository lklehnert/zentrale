//! Choose a repository and grant access to this chat’s SSH identity.
use super::*;
use catalog::{Catalog, Row};
use forms::{load, rows, text};

const SAVE: &str = "setConversationRepository";
pub(super) const CONNECTIONS: &str = "gitConnections";
const LIST: &str = "gitRepositories";

struct Repositories {
    id: Value,
    chat: Value,
}

impl Catalog for Repositories {
    fn query(&self, search: &str, offset: u64) -> (&'static str, Value) {
        (
            LIST,
            json!({"id":self.id,"chat":self.chat,"offset":offset,"search":search}),
        )
    }

    fn page(&self, data: &Value, _: u64) -> (Vec<Row>, Option<u64>) {
        repository_page(&data["gitRepositories"])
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
            let label = format!("{} · {visibility}", text(r, "fullName"));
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
    pub(super) fn add_repository(&mut self) {
        if let Some(target) = self.git_target() {
            target.edit(None)
        }
    }
    pub(super) fn remove_repository(&mut self) {
        let Some(target) = self.git_target() else {
            return;
        };
        load("repositories", json!({"id":target.0}), move |data| {
            target.edit(Some(rows(&data["agent"], "repositories")))
        });
    }
}

impl Target {
    fn edit(self, sources: Option<&[Value]>) {
        let args = json!({"id":self.0,"remove":sources.is_some(),"writable":false});
        let form = if let Some(repos) = sources {
            if repos.is_empty() {
                actions::inspect(
                    tr("Git-Quellen"),
                    tr("Diese Unterhaltung hat keine Git-Quellen."),
                );
                return;
            }
            let options = repos
                .iter()
                .map(|repo| (text(repo, "url").to_owned(), repo["url"].clone()));
            Form::new(tr("Git-Quelle entfernen"), tr("Entfernen"), SAVE, args)
                .select("url", tr("Quelle"), options, &Value::Null)
                .note(tr(
                    "Entfernt die Adresse und den von Zentrale registrierten Zugriff.",
                ))
        } else {
            Form::new(tr("Git-Quelle hinzufügen"), tr("Speichern"), SAVE, args)
                .field(
                    "url",
                    tr("SSH-Adresse oder öffentliche HTTPS-Adresse"),
                    "text",
                    "",
                )
                .note(tr(
                    "Die Zugriffsrechte für diese Adresse werden beim Git-Anbieter vergeben.",
                ))
                .secondary(tr("Git-Konto durchsuchen"), move || self.clone().accounts())
        };
        form.save();
    }

    fn accounts(self) {
        load(CONNECTIONS, json!({}), move |data| {
            let accounts = rows(&data, "gitConnections")
                .iter()
                .filter(|c| c["connected"] == true && c["reauthorizationRequired"] != true)
                .map(|c| (label(c), c["id"].clone()))
                .collect::<Vec<_>>();
            let form = Form::new(
                tr("Git-Konto"),
                if accounts.is_empty() {
                    tr("Zurück")
                } else {
                    tr("Weiter")
                },
                "",
                json!({}),
            )
            .note(tr(
                "Zentrale hinterlegt den SSH-Schlüssel des Chats beim ausgewählten Repository.",
            ))
            .secondary(tr("Git-Verbindungen verwalten"), settings);
            if accounts.is_empty() {
                form.note(tr("Kein verbundenes Konto. Unter Einstellungen → Verbindungen kannst du ein Konto verbinden.")).show(move|_|self.clone().edit(None));
            } else {
                form.choose(tr("Konto"), accounts, move |id| self.clone().search(id))
            }
        });
    }

    fn search(self, id: Value) {
        let form = Form::new(
            tr("Git-Quelle suchen"),
            crate::appearance::variant("Auswählen", "Select"),
            "",
            json!({}),
        )
        .note(tr(
            "Wähle ein Repository, dessen SSH-Zugriff du verwalten kannst.",
        ));
        Repositories {
            id: id.clone(),
            chat: json!(self.0),
        }
        .present(
            form,
            tr("Repositories suchen"),
            tr("Repositories"),
            move |repo| {
                let url = text(&repo, "sshUrl");
                let mut form = Form::new(
                    tr("Git-Quelle hinzufügen"),
                    tr("Verbinden"),
                    "attachGitRepository",
                    json!({"id":self.0,"provider":id,"repo":repo["id"]}),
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
            },
        );
    }
}

pub(super) fn label(account: &Value) -> String {
    let name = match text(account, "kind") {
        "github" => "GitHub",
        "gitlab" => "GitLab",
        _ => text(account, "name"),
    };
    [name, text(account, "baseUrl"), text(account, "userName")]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn settings() {
    providers(false);
}

pub(super) fn providers(global: bool) {
    load(CONNECTIONS, json!({"global":global}), move |data| {
        let options = [
            ("GitHub", "github"),
            ("GitLab", "gitlab"),
            ("Gitea", "gitea"),
            ("Forgejo", "forgejo"),
        ]
        .into_iter()
        .map(|(name, kind)| {
            (
                format!("{} · {name}", tr("Hinzufügen")),
                json!({"name":name,"kind":kind}),
            )
        })
        .chain(rows(&data, CONNECTIONS).iter().map(|provider| {
            (
                format!("{} · {}", text(provider, "name"), text(provider, "baseUrl")),
                provider.clone(),
            )
        }));
        Form::new(tr("Git-Verbindungen"), tr("Weiter"), "", json!({})).choose(
            tr("Git-Anbieter"),
            options,
            move |account| provider_form(account, global),
        );
    });
}

pub(super) fn connect(account: Value, _: bool) {
    provider_form(account, false);
}

fn provider_form(account: Value, global: bool) {
    let kind = text(&account, "kind");
    let existing = account["id"]
        .as_str()
        .filter(|id| id.starts_with("native-git-"));
    let base = match kind {
        "github" => "https://github.com",
        "gitlab" if text(&account, "baseUrl").is_empty() => "https://gitlab.com",
        _ => text(&account, "baseUrl"),
    };
    let mut form = Form::new(
        tr("Git-Verbindung einrichten"),
        tr("Speichern"),
        "configureGitConnection",
        json!({"input":{"kind":kind,"id":existing,"global":global,"baseUrl":base}}),
    )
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
            .show(move |_| providers(global));
        });
    }
    form.show(move |_| providers(global));
}
