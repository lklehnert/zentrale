//! Git accounts supply a list of addresses. Checkout and push always use
//! the conversation's own key, never the OAuth account of the person browsing.
use super::*;
use crate::browser::label as tr;
use catalog::{Catalog, Row};
use forms::{load, rows, text};

const SAVE: &str = "mutation($id:String!,$url:String!,$remove:Boolean!,$writable:Boolean!){
    setConversationRepository(id:$id,url:$url,remove:$remove,writable:$writable)}";
const ACCOUNTS: &str =
    "{gitConnections{id kind name baseUrl connected userName reauthorizationRequired}}";
pub(super) const CONNECTIONS: &str = "{gitConnections{id kind name baseUrl clientId privateNetwork configured connected userName reauthorizationRequired}}";
const LIST:&str="query($id:String!,$search:String!,$offset:Int!,$deployKeys:Boolean!){
    gitRepositories(connectionId:$id,search:$search,offset:$offset,deployKeys:$deployKeys){items{id fullName sshUrl private} hasMore nextOffset}}";

struct Repositories {
    id: Value,
    current: Option<Value>,
}

impl Catalog for Repositories {
    fn query(&self, search: &str, offset: u64) -> (&'static str, Value) {
        (
            LIST,
            json!({"id":self.id,"offset":offset,"search":search,"deployKeys":self.current.is_some()}),
        )
    }

    fn page(&self, data: &Value, _: u64) -> (Vec<Row>, Option<u64>) {
        let page = &data["gitRepositories"];
        let choices = rows(page, "items")
            .iter()
            .filter_map(|r| {
                if self.current.is_none() {
                    zentrale_engine::access::Repository::parse(text(r, "sshUrl"))
                        .filter(|s| s.is_ssh())?;
                }
                let visibility = if r["private"] == true {
                    tr("privat", "private")
                } else {
                    tr("öffentlich", "public")
                };
                let label = format!("{} · {visibility}", text(r, "fullName"));
                Some(Row {
                    label,
                    value: r.clone(),
                    selected: self.current.as_ref() == Some(&r["id"]),
                })
            })
            .collect();
        let next = page["nextOffset"]
            .as_u64()
            .filter(|_| page["hasMore"] == true);
        (choices, next)
    }
}

pub(super) fn choose(value: Value) {
    Target::Managed(value["repositoryId"].clone()).search(value["id"].clone());
}

#[derive(Clone)]
enum Target {
    Managed(Value),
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
            .filter(|a| a.project_id.is_empty() && self.can_write())
            .map(|a| Target::Chat(a.id.clone()))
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
            load(
                "query($id:String!){agent(id:$id){repositories{url readOnly}}}",
                json!({"id":id}),
                move |data| target.edit(Some(rows(&data["agent"], "repositories")), ""),
            );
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
            Self::Managed(_) => return,
        };
        let form = if let Some(repos) = sources {
            if repos.is_empty() {
                actions::inspect("Git-Quellen", "Diese Unterhaltung hat keine Git-Quellen.");
                return;
            }
            let options = repos.iter().map(|repo| {
                let mode = if repo["readOnly"] == true {
                    "Lesen"
                } else {
                    "Lesen und Schreiben"
                };
                (
                    format!("{} · {mode}", text(repo, "url")),
                    repo["url"].clone(),
                )
            });
            Form::new("Git-Quelle entfernen","Entfernen",query,args)
                .select("url","Quelle",options,&Value::Null)
                .note("Lokale Dateien bleiben erhalten. Einen hinterlegten öffentlichen Schlüssel kannst du beim Git-Anbieter löschen.")
        } else {
            let target = self.clone();
            Form::new("Git-Quelle hinzufügen","Speichern",query,args)
                .field("url","SSH-Adresse oder öffentliche HTTPS-Adresse","text",url)
                .secondary("Git-Konto durchsuchen",move||target.clone().accounts())
                .check("writable","Push über SSH erlauben",false)
                .note("Für SSH hinterlege den öffentlichen Schlüssel aus /ssh beim Git-Anbieter. Jede Unterhaltung hat einen eigenen Schlüssel.")
        };
        form.show(move|data|if let Self::Private(send)=&self{
            send(json!({"type":"repository","text":data["url"],"remove":data["remove"],"writable":data["writable"]}));
        });
    }

    fn accounts(self) {
        load(ACCOUNTS, json!({}), move |data| {
            let accounts = rows(&data, "gitConnections")
                .iter()
                .filter(|c| c["connected"] == true && c["reauthorizationRequired"] != true)
                .map(|c| (label(c), c["id"].clone()))
                .collect::<Vec<_>>();
            let mut form = Form::new(
                "Git-Konto",
                if accounts.is_empty() {
                    "Zurück"
                } else {
                    "Weiter"
                },
                "",
                json!({}),
            )
            .note("Du übernimmst nur die Adresse. Der Agent erhält keinen Zugriff auf dein Konto.");
            if matches!(self, Self::Chat(_)) {
                form = form.secondary("Git-Verbindungen verwalten", settings)
            }
            if accounts.is_empty() {
                form.note("Kein verbundenes Konto. Unter Einstellungen → Verbindungen kannst du ein Konto verbinden.").show(move|_|self.clone().edit(None,""));
            } else {
                form.choose("Konto", accounts, move |id| self.clone().search(id))
            }
        });
    }

    fn search(self, id: Value) {
        let current = match &self {
            Self::Managed(selected) => Some(selected.clone()),
            _ => None,
        };
        let mut form = Form::new(
            tr("Git-Quelle suchen", "Find repository"),
            tr("Auswählen", "Select"),
            "",
            json!({}),
        );
        if !matches!(self, Self::Private(_)) {
            let target = self.clone();
            let account = id.clone();
            form = form.secondary(tr("Repository erstellen", "Create repository"), move || {
                target.clone().create(account.clone())
            });
            let target = self.clone();
            let account = id.clone();
            form = form.secondary(tr("Liste aktualisieren", "Refresh list"), move || {
                let (target, id) = (target.clone(), account.clone());
                load(
                    "mutation($id:String!){refreshGitRepositories(connectionId:$id)}",
                    json!({"id":id}),
                    move |_| target.search(id),
                )
            });
        }
        let note = if current.is_some() {
            tr(
                "Angezeigt werden Repositories, deren Deploy-Keys du verwalten kannst.",
                "Only repositories where you can manage deploy keys are shown.",
            )
        } else {
            tr(
                "Für die Auswahl genügt Lesezugriff. Für SSH braucht die Unterhaltung einen eigenen freigegebenen Schlüssel.",
                "Read access is enough to select a repository. For SSH, authorize the conversation’s key.",
            )
        };
        Repositories {
            id: id.clone(),
            current,
        }
        .present(
            form.note(note),
            tr("Repositories suchen", "Search repositories"),
            "Repositories",
            move |repo| self.clone().selected(&id, &repo),
        );
    }

    fn selected(self, account: &Value, repo: &Value) {
        if matches!(self, Self::Managed(_)) {
            forms::panel().set_return_value(&json!({"gitConnectionId":account,"repositoryId":repo["id"],"repositoryName":repo["fullName"]}).to_string());
        } else {
            self.edit(None, text(repo, "sshUrl"));
        }
    }

    fn create(self, id: Value) {
        load(
            "query($id:String!){gitNamespaces(connectionId:$id){id name}}",
            json!({"id":id}),
            move |data| {
                let names = rows(&data, "gitNamespaces")
                    .iter()
                    .map(|n| (text(n, "name").to_owned(), n["id"].clone()));
                let title = tr("Repository erstellen", "Create repository");
                Form::new(title,title,"mutation($input:GitRepositoryInputInput!){createGitRepository(input:$input){id fullName sshUrl}}",
                json!({"input":{"connectionId":id}}))
                .select("input.namespaceId",tr("Konto oder Organisation","Account or organization"),names,&Value::Null)
                .field("input.name",tr("Repository-Name","Repository name"),"text","")
                .field("input.description",tr("Beschreibung (optional)","Description (optional)"),"text?","")
                .check("input.private",tr("Privates Repository","Private repository"),true)
                .show(move |d|self.clone().selected(&id,&d["createGitRepository"]));
            },
        )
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
    load(CONNECTIONS, json!({}), |data| {
        let mut options = rows(&data, "gitConnections")
            .iter()
            .map(|c| (label(c), c.clone()))
            .collect::<Vec<_>>();
        for kind in ["Gitea", "Forgejo"] {
            options.push((
                format!("{kind} hinzufügen"),
                json!({"kind":kind.to_lowercase()}),
            ));
        }
        Form::new("Git-Verbindungen", "Weiter", "", json!({})).choose(
            "Konto",
            options,
            |account| {
                if account["configured"] != true {
                    connect(account, true);
                    return;
                }
                let id = account["id"].clone();
                let mut form = Form::new(&label(&account), "Anmelden", "", json!({}))
                    .note(rights(text(&account, "kind")))
                    .secondary("Einstellungen ändern", move || {
                        connect(account.clone(), true)
                    });
                if !id.is_null() {
                    let key = id.clone();
                    form = form.secondary("Verbindung trennen", move || {
                        Form::new(
                            "Git-Verbindung trennen?",
                            "Trennen",
                            "mutation($id:String!){disconnectGitConnection(connectionId:$id)}",
                            json!({"id":key}),
                        )
                        .save();
                    });
                }
                form.show(move |_| login::git(id.clone()))
            },
        );
    })
}

fn rights(kind: &str) -> &'static str {
    match kind {
        "forgejo" => tr(
            "Die Anmeldung gewährt breiten Account-Zugriff. Forgejo schränkt OAuth-Tokens nicht über Scopes ein. Agenten erhalten nur Repository-Schlüssel.",
            "Sign-in grants broad account access. Forgejo does not limit OAuth tokens by scope. Agents receive only repository keys.",
        ),
        "gitea" => tr(
            "Ab Gitea 1.23 kann die Zentrale dein Profil lesen und Repositories sowie Organisationen bearbeiten, etwa für Deploy-Keys.",
            "With Gitea 1.23 or later Zentrale can read your profile and manage repositories and organizations, including deploy keys.",
        ),
        "gitlab" => tr(
            "Aktiviere die Geräteanmeldung und die Berechtigung api in deiner OAuth-App für GitLab.",
            "Enable the device flow and the api permission in your GitLab OAuth app.",
        ),
        _ => tr(
            "Aktiviere die Geräteanmeldung in deiner OAuth-App für GitHub. Die Zentrale kann Repositories erstellen und Deploy-Keys verwalten.",
            "Enable the device flow in your GitHub OAuth app. Zentrale can create repositories and manage deploy keys.",
        ),
    }
}

pub(super) fn connect(account: Value, configure: bool) {
    if !configure && account["configured"] == true {
        login::git(account["id"].clone());
        return;
    }
    let kind = text(&account, "kind");
    let forge = matches!(kind, "gitea" | "forgejo");
    let base = text(&account, "baseUrl");
    let mut form = Form::new(
        tr("Git-Verbindung einrichten", "Configure Git connection"),
        if configure {
            tr("Speichern", "Save")
        } else {
            tr("Weiter zur Anmeldung", "Continue to sign in")
        },
        "mutation($input:GitConnectionConfigInput!){configureGitConnection(input:$input){id}}",
        json!({"input":{"kind":kind,"id":text(&account,"id")}}),
    )
    .note(rights(kind));
    if forge {
        form=form.field("input.name","Name","text",text(&account,"name"))
            .check("input.privateNetwork",tr("Verbindungen ins private Netzwerk erlauben","Allow connections to the private network"),account["privateNetwork"]==true)
            .note(tr("Registriere eine OAuth-App mit PKCE (S256). Erlaube den Zugriff aufs interne Netzwerk nur für vertrauenswürdige Server. Link-Local- und Metadaten-Adressen bleiben gesperrt.","Register an OAuth app with PKCE (S256). Allow private network access only for trusted servers. Link-local and metadata addresses remain blocked."))
            .readonly(tr("OAuth-Callback-Adresse","OAuth callback URL"),&login::callback());
    } else {
        let url = if kind == "github" {
            "https://github.com/settings/developers".to_owned()
        } else {
            format!(
                "{}/-/user_settings/applications",
                base.trim_end_matches('/')
            )
        };
        form = form.link(tr("OAuth-App registrieren ↗", "Register OAuth app ↗"), &url)
    }
    if kind != "github" {
        form = form
            .field(
                "input.baseUrl",
                if forge {
                    tr("Instanz-Adresse", "Instance URL")
                } else {
                    tr("GitLab-Adresse", "GitLab URL")
                },
                "url",
                base,
            )
            .field(
                "input.clientSecret",
                tr("Client-Secret (optional)", "Client secret (optional)"),
                "password?",
                "",
            )
            .note(tr(
                "Lass das Feld leer, um ein vorhandenes Secret zu behalten.",
                "Leave blank to keep an existing secret.",
            ));
    }
    form.field(
        "input.clientId",
        tr("OAuth-App Client-ID", "OAuth app client ID"),
        "text",
        text(&account, "clientId"),
    )
    .show(move |data| {
        if configure {
            actions::inspect(
                tr("Gespeichert", "Saved"),
                tr(
                    "Wähle die Verbindung und melde dich beim Anbieter an.",
                    "Choose the connection and sign in with the provider.",
                ),
            )
        } else {
            login::git(data["configureGitConnection"]["id"].clone());
        }
    });
}
