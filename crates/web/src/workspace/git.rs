//! Git accounts supply a list of addresses. Checkout and push always use
//! the conversation's own key, never the OAuth account of the person browsing.
use super::*;
use catalog::{Catalog, Row};
use forms::{load, rows, text};

const SAVE: &str = "setConversationRepository";
pub(super) const CONNECTIONS: &str = "gitConnections";
const LIST: &str = "gitRepositories";

struct Repositories {
    id: Value,
}

impl Catalog for Repositories {
    fn query(&self, search: &str, offset: u64) -> (&'static str, Value) {
        (
            LIST,
            json!({"id":self.id,"offset":offset,"search":search,"deployKeys":false}),
        )
    }

    fn page(&self, data: &Value, _: u64) -> (Vec<Row>, Option<u64>) {
        let page = &data["gitRepositories"];
        let choices = rows(page, "items")
            .iter()
            .filter_map(|r| {
                zentrale_engine::access::Repository::parse(text(r, "sshUrl"))
                    .filter(|s| s.is_ssh())?;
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
}

#[derive(Clone)]
enum Target {
    Chat(String),
    Private(Rc<dyn Fn(Value)>),
}

impl Workspace {
    fn git_target(&self) -> Option<Target> {
        if let Some(chat) = &self.private {
            return Some(Target::Private(chat.control()));
        }
        self.chat
            .agent
            .as_ref()
            .filter(|a| a.project_id.is_empty() && self.chat.can_write())
            .map(|a| Target::Chat(a.id.clone()))
    }
    pub(super) fn inspect_repository(&mut self) {
        let Some(Target::Chat(id)) = self.git_target() else {
            return;
        };
        load("repositories", json!({"id":id}), move |data| {
            let sources = rows(&data["agent"], "repositories");
            let title = tr("Git-Quelle durchsuchen");
            if sources.is_empty() {
                return actions::inspect(title, tr("Diese Unterhaltung hat keine Git-Quellen."));
            }
            let options = sources
                .iter()
                .enumerate()
                .map(|(i, r)| (text(r, "url").to_owned(), json!(i + 1)));
            let actions = [
                (tr("Dateien auflisten"), "list"),
                (tr("Datei lesen"), "read"),
                (tr("Nach Text suchen"), "search"),
            ];
            let form = Form::new(
                title,
                tr("Öffnen"),
                "inspectRepository",
                json!({"id":id,"query":{}}),
            )
            .select("query.source", tr("Quelle"), options, &json!(1))
            .select(
                "query.operation",
                tr("Aktion"),
                settings::pick(&actions),
                &json!("list"),
            )
            .field(
                "query.path",
                tr("Pfad zur Datei oder zum Ordner"),
                "blank",
                "",
            )
            .field("query.query", tr("Suchtext"), "blank", "");
            let operation: web_sys::HtmlSelectElement = form.control("query.operation");
            let path: web_sys::HtmlInputElement = form.control("query.path");
            let search: web_sys::HtmlInputElement = form.control("query.query");
            let update = move |picker: &web_sys::HtmlSelectElement| {
                let action = actions[picker.selected_index() as usize].1;
                path.set_required(action == "read");
                search.set_required(action == "search");
                search.set_disabled(action != "search");
                search
                    .parent_element()
                    .unwrap()
                    .unchecked_into::<web_sys::HtmlElement>()
                    .set_hidden(action != "search");
            };
            update(&operation);
            let change = Closure::<dyn Fn(web_sys::Event)>::new(move |e: web_sys::Event| {
                update(&e.target().unwrap().unchecked_into());
            });
            operation.set_onchange(Some(change.into_js_value().unchecked_ref()));
            form.show(move |d| {
                let content = text(&d["inspectRepository"], "content");
                let form = Form::new(title, tr("Schließen"), "", json!({}));
                if content.is_empty() {
                    form.note(tr("Keine Ergebnisse.")).save()
                } else {
                    form.preview("pre").set_text_content(Some(content))
                }
            });
        });
    }
    pub(super) fn add_repository(&mut self) {
        if let Some(target) = self.git_target() {
            target.edit(None, "")
        }
    }
    pub(super) fn remove_repository(&mut self) {
        let Some(target) = self.git_target() else {
            return;
        };
        if let Some(chat) = &self.private {
            target.edit(
                Some(
                    chat.session
                        .repositories
                        .as_array()
                        .map_or(&[], Vec::as_slice),
                ),
                "",
            );
        } else if let Target::Chat(id) = &target {
            load("repositories", json!({"id":id}), move |data| {
                target.edit(Some(rows(&data["agent"], "repositories")), "")
            });
        }
    }
}

impl Target {
    fn edit(self, sources: Option<&[Value]>, url: &str) {
        let mut args = json!({"remove":sources.is_some(),"writable":false});
        let query = match &self {
            Self::Chat(id) => {
                args["id"] = json!(id);
                SAVE
            }
            Self::Private(_) => "",
        };
        let form = if let Some(repos) = sources {
            if repos.is_empty() {
                actions::inspect(
                    tr("Git-Quellen"),
                    tr("Diese Unterhaltung hat keine Git-Quellen."),
                );
                return;
            }
            let options = repos.iter().map(|repo| {
                let mode = if repo["readOnly"] == true {
                    tr("Lesen")
                } else {
                    tr("Lesen und Schreiben")
                };
                (
                    format!("{} · {mode}", text(repo, "url")),
                    repo["url"].clone(),
                )
            });
            Form::new(tr("Git-Quelle entfernen"),tr("Entfernen"),query,args)
                .select("url",tr("Quelle"),options,&Value::Null)
                .note(tr("Entfernt die Adresse aus diesem Chat. Hinterlegte Schlüssel musst du beim Git-Anbieter löschen."))
        } else {
            let target = self.clone();
            Form::new(tr("Git-Quelle hinzufügen"),tr("Speichern"),query,args)
                .field("url",tr("SSH-Adresse oder öffentliche HTTPS-Adresse"),"text",url)
                .secondary(tr("Git-Konto durchsuchen"),move||target.clone().accounts())
                .check("writable",tr("Push über SSH erlauben"),false)
                .note(tr("Mit /diff kannst du Vorschläge prüfen und auf einen neuen Branch pushen."))
                .note(tr("Der Agent kann eingecheckte Dateien lesen und an das Modell senden. Mit VPN oder Tor ist der Git-Zugriff gesperrt."))
        };
        form.show(move|data|if let Self::Private(send)=&self{
            send(json!({"type":"repository","text":data["url"],"remove":data["remove"],"writable":data["writable"]}));
        });
    }

    fn accounts(self) {
        load(CONNECTIONS, json!({}), move |data| {
            let accounts = rows(&data, "gitConnections")
                .iter()
                .filter(|c| c["connected"] == true && c["reauthorizationRequired"] != true)
                .map(|c| (label(c), c["id"].clone()))
                .collect::<Vec<_>>();
            let mut form = Form::new(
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
                "Du übernimmst nur die Adresse. Der Agent erhält keinen Zugriff auf dein Konto.",
            ));
            if matches!(self, Self::Chat(_)) {
                form = form.secondary(tr("Git-Verbindungen verwalten"), settings)
            }
            if accounts.is_empty() {
                form.note(tr("Kein verbundenes Konto. Unter Einstellungen → Verbindungen kannst du ein Konto verbinden.")).show(move|_|self.clone().edit(None,""));
            } else {
                form.choose(tr("Konto"), accounts, move |id| self.clone().search(id))
            }
        });
    }

    fn search(self, id: Value) {
        let mut form = Form::new(
            tr("Git-Quelle suchen"),
            crate::appearance::variant("Auswählen", "Select"),
            "",
            json!({}),
        );
        if !matches!(self, Self::Private(_)) {
            let target = self.clone();
            let account = id.clone();
            form = form.secondary(tr("Repository erstellen"), move || {
                target.clone().create(account.clone())
            });
            let target = self.clone();
            let account = id.clone();
            form = form.secondary(tr("Liste aktualisieren"), move || {
                let (target, id) = (target.clone(), account.clone());
                load("refreshGitRepositories", json!({"id":id}), move |_| {
                    target.search(id)
                })
            });
        }
        let note = tr(
            "Für die Auswahl genügt Lesezugriff. Für SSH braucht die Unterhaltung einen eigenen freigegebenen Schlüssel.",
        );
        Repositories { id }.present(
            form.note(note),
            tr("Repositories suchen"),
            tr("Repositories"),
            move |repo| self.clone().edit(None, text(&repo, "sshUrl")),
        );
    }

    fn create(self, id: Value) {
        load("gitNamespaces", json!({"id":id}), move |data| {
            let names = rows(&data, "gitNamespaces")
                .iter()
                .map(|n| (text(n, "name").to_owned(), n["id"].clone()));
            let title = tr("Repository erstellen");
            Form::new(
                title,
                title,
                "createGitRepository",
                json!({"input":{"connectionId":id}}),
            )
            .select(
                "input.namespaceId",
                tr("Konto oder Organisation"),
                names,
                &Value::Null,
            )
            .field("input.name", tr("Repository-Name"), "text", "")
            .field(
                "input.description",
                tr("Beschreibung (optional)"),
                "text?",
                "",
            )
            .check("input.private", tr("Privates Repository"), true)
            .show(move |d| {
                self.clone()
                    .edit(None, text(&d["createGitRepository"], "sshUrl"))
            });
        })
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
    super::settings::overview("git")
}

fn rights(kind: &str) -> &'static str {
    match kind {
        "forgejo" => tr(
            "Die Anmeldung gewährt breiten Account-Zugriff. Forgejo schränkt OAuth-Tokens nicht über Scopes ein. Agenten erhalten nur Repository-Schlüssel.",
        ),
        "gitea" => tr(
            "Ab Gitea 1.23 kann die Zentrale dein Profil lesen und Repositories sowie Organisationen bearbeiten, etwa für Deploy-Keys.",
        ),
        "gitlab" => tr(
            "Aktiviere die Geräteanmeldung und die Berechtigung api in deiner OAuth-App für GitLab.",
        ),
        _ => tr(
            "Aktiviere die Geräteanmeldung in deiner OAuth-App für GitHub. Die Zentrale kann Repositories erstellen und Deploy-Keys verwalten.",
        ),
    }
}

pub(super) fn connect(account: Value, configure: bool) {
    if !configure && account["configured"] == true {
        login::git(account["id"].clone());
        return;
    }
    const CONFIGURE: &str = "configureGitConnection";
    let kind = text(&account, "kind");
    let forge = matches!(kind, "gitea" | "forgejo");
    let base = text(&account, "baseUrl");
    let mut form = Form::new(
        tr("Git-Verbindung einrichten"),
        if configure {
            tr("Speichern")
        } else {
            tr("Weiter zur Anmeldung")
        },
        CONFIGURE,
        json!({"input":{"kind":kind,"id":text(&account,"id")}}),
    )
    .note(rights(kind));
    if forge {
        form=form.field("input.name","Name","text",text(&account,"name"))
            .check("input.privateNetwork",tr("Verbindungen ins private Netzwerk erlauben"),account["privateNetwork"]==true)
            .note(tr("Registriere eine OAuth-App mit PKCE (S256). Erlaube den Zugriff aufs interne Netzwerk nur für vertrauenswürdige Server. Link-Local- und Metadaten-Adressen bleiben gesperrt."))
            .readonly(tr("OAuth-Callback-Adresse"),&login::callback());
    } else {
        let url = if kind == "github" {
            "https://github.com/settings/developers".to_owned()
        } else {
            format!(
                "{}/-/user_settings/applications",
                base.trim_end_matches('/')
            )
        };
        form = form.link(tr("OAuth-App registrieren ↗"), &url)
    }
    if kind != "github" {
        form = form
            .field(
                "input.baseUrl",
                if forge {
                    tr("Instanz-Adresse")
                } else {
                    tr("GitLab-Adresse")
                },
                "url",
                base,
            )
            .field(
                "input.clientSecret",
                tr("Client-Secret (optional)"),
                "password?",
                "",
            )
            .note(tr(
                "Lass das Feld leer, um ein vorhandenes Secret zu behalten.",
            ));
    }
    let form = form.field(
        "input.clientId",
        tr("OAuth-App Client-ID"),
        "text",
        text(&account, "clientId"),
    );
    if !configure {
        Form::action(&form.controls, tr("Nur speichern"), "save");
    }
    form.execute(
        move |args, action| async move {
            let data = crate::browser::post(CONFIGURE, args).await?;
            let id = data["configureGitConnection"]["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(tr("Speichern nicht bestätigt."))?;
            Ok(forms::Submitted::Finish(if configure || action == "save" {
                Value::Null
            } else {
                json!(id)
            }))
        },
        |id| {
            if id.is_null() {
                actions::inspect(
                    tr("Gespeichert"),
                    tr("Wähle die Verbindung und melde dich beim Anbieter an."),
                )
            } else {
                login::git(id)
            }
        },
    );
}
