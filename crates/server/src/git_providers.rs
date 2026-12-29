//! Forge credentials live on the server. Callers deal with repository IDs and
//! SSH addresses. Provider URLs and HTTP request details remain in this module.
use super::*;
use std::process::Stdio;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zentrale_engine::forge;

mod legacy;
pub(crate) use legacy::activate;

const PREFIX: &str = "native-git-";
const INVALID: &str = "Ungültiger Git-Anbieter.";
const FAILED: &str = "Der Git-Anbieter hat die Anfrage abgelehnt oder ist nicht erreichbar.";
const RECORDS: &str = "FROM integrations WHERE kind='git_account' AND id GLOB 'native-git-*'";

fn credential(id: &str) -> String {
    format!("native/git/{id}")
}

pub fn list(db: &Connection, user: &Value, scope: Option<bool>) -> Result<Value> {
    let owner = text(user, "id");
    if scope == Some(true) {
        chat::admin(user)?;
    }
    let sql = format!("SELECT json_set(data,'$.connected',json('true')) {RECORDS}
        AND (?2 IS NULL AND (owner_id=?1 OR owner_id='') OR owner_id=CASE ?2 WHEN 1 THEN '' WHEN 0 THEN ?1 END)
        ORDER BY owner_id='',data->>'name',id");
    Ok(chat::rows(db, &sql, params![owner, scope])?.into())
}

fn config(db: &Connection, user: &Value, id: &str) -> Result<Value> {
    let sql = format!("SELECT data {RECORDS} AND id=?1 AND owner_id IN ('',?2)");
    db.query_row(&sql, params![id, text(user, "id")], |row| {
        row.get::<_, Value>(0)
    })
    .optional()?
    .ok_or(INVALID.into())
}

fn origin(kind: &str, value: &str) -> Result<String> {
    let default = match kind {
        "github" => "https://github.com",
        "gitlab" => "https://gitlab.com",
        "gitea" | "forgejo" => "",
        _ => return Err(INVALID.into()),
    };
    let value = if value.is_empty() { default } else { value };
    if kind == "github" && value.trim_end_matches('/') != default {
        return Err(INVALID.into());
    }
    let uri: Uri = value.parse().map_err(|_| INVALID)?;
    if uri.scheme_str() != Some("https")
        || !matches!(uri.path(), "" | "/")
        || uri.query().is_some()
        || uri.authority().is_none_or(|a| a.as_str().contains('@'))
    {
        return Err("Bitte den HTTPS-Ursprung des Git-Anbieters angeben.".into());
    }
    Ok(uri.to_string().trim_end_matches('/').to_owned())
}

fn allowed(db: &Connection, kind: &str, origin: &str) -> Result<bool> {
    if matches!(
        (kind, origin),
        ("github", "https://github.com") | ("gitlab", "https://gitlab.com")
    ) {
        return Ok(true);
    }
    let sql = format!(
        "SELECT EXISTS(SELECT 1 {RECORDS} AND owner_id='' AND data->>'kind'=? AND data->>'baseUrl'=?)"
    );
    Ok(db.query_row(&sql, [kind, origin], |r| r.get(0))?)
}

fn configure(store: &mut Store, user: &Value, args: &Value) -> Result<Value> {
    let input = &args["input"];
    let global = input["global"] == true;
    if global {
        chat::admin(user)?;
    }
    let owner = if global { "" } else { text(user, "id") };
    let kind = text(input, "kind");
    let base = origin(kind, text(input, "baseUrl").trim())?;
    let name = config::display_name(text(input, "name")).ok_or(INVALID)?;
    let mut previous = Value::Null;
    let id = match text(input, "id") {
        "" => format!("{PREFIX}{}", crate::id()?),
        old => {
            let existing = config(&store.db, user, old)?;
            if existing["ownerId"] != owner
                || existing["baseUrl"] != base
                || existing["kind"] != kind
            {
                return Err(INVALID.into());
            }
            previous = existing;
            old.to_owned()
        }
    };
    if !global && previous["importedOrigin"] != true && !allowed(&store.db, kind, &base)? {
        return Err("Dieser Git-Anbieter muss zuerst global eingerichtet werden.".into());
    }
    let raw = text(input, "token").trim();
    let token = if raw.is_empty() {
        Zeroizing::new(
            store
                .read(&credential(&id))
                .map_err(|_| Error::Internal)?
                .ok_or(INVALID)?,
        )
    } else {
        if raw.len() > 2000 || !raw.bytes().all(|c| c.is_ascii_graphic()) {
            return Err(INVALID.into());
        }
        Zeroizing::new(raw.as_bytes().to_vec())
    };
    let mut data = json!({"id":id,"name":name,"ownerId":owner,"baseUrl":base,"kind":kind});
    if previous["importedOrigin"] == true {
        data["importedOrigin"] = true.into();
        if raw.is_empty() {
            data["legacyOAuth"] = previous["legacyOAuth"].clone();
            data["userName"] = previous["userName"].clone();
        }
    }
    store
        .with_credential(&credential(&id), Some(&token), |db| {
            db.execute(
                "INSERT INTO integrations (kind,id,parent_id,data,created_at)
             VALUES ('git_account',?,'',?,?) ON CONFLICT(kind,id) DO UPDATE SET data=excluded.data",
                params![
                    id,
                    data,
                    timestamp(db).map_err(|_| "timestamp unavailable")?
                ],
            )?;
            Ok(())
        })
        .map_err(|_| Error::Internal)?;
    Ok(data)
}

struct Account {
    info: Value,
    token: Zeroizing<Vec<u8>>,
    oauth: Option<legacy::Session>,
}

impl Account {
    fn load(store: &mut Store, user: &Value, id: &str) -> Result<Self> {
        let info = config(&store.db, user, id)?;
        let kind = text(&info, "kind");
        let base = text(&info, "baseUrl");
        origin(kind, base)?;
        if info["ownerId"] != ""
            && info["importedOrigin"] != true
            && !allowed(&store.db, kind, base)?
        {
            return Err(INVALID.into());
        }
        let token = Zeroizing::new(
            store
                .read(&credential(id))
                .map_err(|_| Error::Internal)?
                .ok_or(INVALID)?,
        );
        let (token, oauth) = if info["legacyOAuth"] == true {
            let mut session: legacy::Session =
                serde_json::from_slice(&token).map_err(|_| FAILED)?;
            (
                Zeroizing::new(std::mem::take(&mut session.access).into_bytes()),
                Some(session),
            )
        } else {
            (token, None)
        };
        Ok(Self { info, token, oauth })
    }

    async fn call(
        &self,
        routes: &routes::Routes,
        network: Network,
        path: &str,
        body: Option<&Value>,
        delete: bool,
    ) -> Result<String> {
        let kind = text(&self.info, "kind");
        let base = text(&self.info, "baseUrl");
        let api = match kind {
            "github" => "https://api.github.com".to_owned(),
            "gitlab" => format!("{base}/api/v4"),
            _ => format!("{base}/api/v1"),
        };
        let key = std::str::from_utf8(&self.token).map_err(|_| INVALID)?;
        let authorization = Zeroizing::new(format!(
            "{} {key}",
            if kind == "github" || self.oauth.is_some() {
                "Bearer"
            } else {
                "token"
            }
        ));
        let header = if self.oauth.is_some() {
            ("Authorization", authorization.as_str())
        } else if kind == "gitlab" {
            ("PRIVATE-TOKEN", key)
        } else {
            ("Authorization", authorization.as_str())
        };
        let mut cmd = endpoint::curl(Some(header)).map_err(|_| FAILED)?;
        cmd.args([
            "--proto",
            "=https",
            "--max-time",
            "20",
            "--max-filesize",
            "2097152",
            "--header",
            "Accept: application/json",
            "--user-agent",
            "Zentrale",
        ])
        .arg("--url")
        .arg(format!("{api}{path}"));
        if body.is_some() {
            cmd.args([
                "--header",
                "Content-Type: application/json",
                "--data-binary",
                "@-",
            ])
            .stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        if delete {
            cmd.args(["--request", "DELETE"]);
        }
        let _route = routes.bind(network, &mut cmd).await.map_err(|_| FAILED)?;
        let mut child = cmd.spawn().map_err(|_| FAILED)?;
        if let Some(body) = body {
            let bytes = serde_json::to_vec(body).map_err(|_| Error::Internal)?;
            child
                .stdin
                .take()
                .ok_or(Error::Internal)?
                .write_all(&bytes)
                .await
                .map_err(|_| FAILED)?;
        }
        let mut bytes = Vec::new();
        child
            .stdout
            .take()
            .ok_or(Error::Internal)?
            .take(2_097_153)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| FAILED)?;
        if bytes.len() > 2_097_152 || !child.wait().await.map_err(|_| FAILED)?.success() {
            return Err(FAILED.into());
        }
        String::from_utf8(bytes).map_err(|_| FAILED.into())
    }
}

async fn repository_page(
    app: &App,
    account: Account,
    network: Network,
    page: u64,
    search: &str,
) -> Result<(Vec<Value>, bool)> {
    if page >= 100 {
        return Err(INVALID.into());
    }
    let account = legacy::authorize(app, account, network).await?;
    let kind = text(&account.info, "kind");
    // forge::step owns provider paths and normalization. Offsets count
    // provider pages so the picker can reuse the same paging interface.
    let first = forge::step(kind, "", "repos", "", "", 0, "").map_err(|_| INVALID)?;
    let first = text(&first, "path");
    let path = first.strip_suffix("page=1").ok_or(Error::Internal)?;
    let raw = account
        .call(
            &app.turns.routes,
            network,
            &format!("{path}page={}", page + 1),
            None,
            false,
        )
        .await?;
    let result =
        forge::step(kind, "", "repos", "", "", page as u32 + 1, &raw).map_err(|_| FAILED)?;
    let items = result["items"]
        .as_array()
        .ok_or(FAILED)?
        .iter()
        .filter(|repo| text(repo, "fullName").to_lowercase().contains(search))
        .cloned()
        .collect::<Vec<_>>();
    Ok((items, result["path"].is_string()))
}

pub async fn repositories(app: &App, headers: &HeaderMap, input: &Value) -> Result<Value> {
    let single = input["id"].as_str();
    let offset = input["offset"].as_u64().unwrap_or_default();
    let search = text(input, "search").trim().to_lowercase();
    let (jobs, connected, network) = {
        let mut store = app.store()?;
        let user = app.require(&store.db, headers)?;
        let network = if let Some(id) = input["chat"].as_str() {
            let chat = chat::editable(&store.db, text(&user, "id"), id)?;
            Network::read(&chat, "requireVpn")?
        } else {
            Network::Direct
        };
        let mut jobs = Vec::new();
        let connected = if let Some(id) = single {
            jobs.push((id.to_owned(), offset, Account::load(&mut store, &user, id)));
            true
        } else {
            let providers = list(&store.db, &user, None)?;
            let providers = providers.as_array().ok_or(Error::Internal)?;
            for provider in providers {
                let id = text(provider, "id");
                let page = if offset == 0 {
                    Some(0)
                } else {
                    input["pages"][id].as_u64()
                };
                if let Some(page) = page {
                    jobs.push((id.to_owned(), page, Account::load(&mut store, &user, id)));
                }
            }
            !providers.is_empty()
        };
        (jobs, connected, network)
    };
    if single.is_some() {
        let (_, page, account) = jobs.into_iter().next().ok_or(Error::Internal)?;
        let (items, has_more) = repository_page(app, account?, network, page, &search).await?;
        app.require(&app.store()?.db, headers)?;
        return Ok(
            json!({"gitRepositories":{"items":items,"nextOffset":page+1,"hasMore":has_more}}),
        );
    }

    // Each provider keeps its own page, so a failed request can be retried
    // without skipping results or fetching accounts that have been exhausted.
    let mut remaining = jobs.into_iter();
    let mut pending = tokio::task::JoinSet::new();
    let mut pages = serde_json::Map::new();
    let mut items = Vec::new();
    let mut incomplete = false;
    let mut loaded = false;
    loop {
        for (id, page, account) in remaining.by_ref().take(6 - pending.len()) {
            let (app, search) = (app.clone(), search.clone());
            pending.spawn(async move {
                let result = match account {
                    Ok(account) => {
                        let name = text(&account.info, "name").to_owned();
                        repository_page(&app, account, network, page, &search)
                            .await
                            .map(|(repos, more)| (repos, more, name))
                    }
                    Err(error) => Err(error),
                };
                (id, page, result)
            });
        }
        let Some(reply) = pending.join_next().await else {
            break;
        };
        let (id, page, result) = reply.map_err(|_| Error::Internal)?;
        match result {
            Ok((repos, more, name)) => {
                loaded = true;
                if more {
                    pages.insert(id.clone(), (page + 1).into());
                }
                items.extend(repos.into_iter().map(|mut repo| {
                    repo["provider"] = json!(id);
                    repo["providerName"] = json!(name);
                    repo
                }));
            }
            Err(_) => {
                incomplete = true;
                pages.insert(id, page.into());
            }
        }
    }
    app.require(&app.store()?.db, headers)?;
    if incomplete && !loaded {
        return Err(FAILED.into());
    }
    items.sort_by(|a, b| {
        (
            text(a, "fullName"),
            text(a, "providerName"),
            text(a, "provider"),
        )
            .cmp(&(
                text(b, "fullName"),
                text(b, "providerName"),
                text(b, "provider"),
            ))
    });
    Ok(json!({"gitRepositories":{
        "items":items,"nextOffset":offset.saturating_add(1),"hasMore":!pages.is_empty(),
        "pages":pages,"connected":connected,"incomplete":incomplete
    }}))
}

// Serializing these short mutations prevents duplicate deploy keys when a
// browser retries. The binding is written before the remote request.
static MUTATIONS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const BINDINGS: &str =
    "FROM targets WHERE kind='repository_binding' AND id GLOB 'native-binding/*'";

pub async fn manage(app: &App, headers: &HeaderMap, request: &Request) -> Result<Value> {
    let _mutation = MUTATIONS.lock().await;
    let mut store = app.store()?;
    let user = app.require(&store.db, headers)?;
    let result = if request.query == "configureGitConnection" {
        configure(&mut store, &user, &request.variables)?
    } else {
        disconnect(&mut store, &user, text(&request.variables, "id"))?;
        json!(true)
    };
    app.changed.send_replace(());
    Ok(json!({request.query.as_str():result}))
}

fn disconnect(store: &mut Store, user: &Value, id: &str) -> Result<()> {
    let connection = config(&store.db, user, id)?;
    if connection["ownerId"] == "" {
        chat::admin(user)?;
    }
    let used: bool = store.db.query_row(
        &format!("SELECT EXISTS(SELECT 1 {BINDINGS} AND data->>'provider'=?)"),
        [id],
        |row| row.get(0),
    )?;
    if used {
        return Err("Entferne zuerst die über diese Verbindung hinzugefügten Git-Quellen.".into());
    }
    store
        .with_credential(&credential(id), None, |db| {
            db.execute(
                "DELETE FROM integrations WHERE kind='git_account' AND id=?",
                [id],
            )?;
            Ok(())
        })
        .map_err(|_| Error::Internal)
}

pub(crate) fn active(db: &Connection, owner: &str, chat: &str) -> Result<Vec<Value>> {
    chat::rows(
        db,
        &format!(
            "SELECT data {BINDINGS} AND parent_id=? AND owner_id=? AND json_type(data,'$.keyId')='integer' ORDER BY id"
        ),
        params![chat, owner],
    )
}

pub async fn attach(app: &App, headers: &HeaderMap, input: &Value) -> Result<Value> {
    let _mutation = MUTATIONS.lock().await;
    let agent = text(input, "id");
    let provider = text(input, "provider");
    let repo = text(input, "repo");
    let compatible = input["compatible"] == true;
    let writable = input["writable"] == true;
    let (account, owner, network) = {
        let mut store = app.store()?;
        let user = app.require(&store.db, headers)?;
        let owner = text(&user, "id");
        let chat = chat::editable(&store.db, owner, agent)?;
        if lifecycle::busy(&store.db, agent)? {
            return Err("Halte den Chat an, bevor du eine Git-Quelle verbindest.".into());
        }
        let account = Account::load(&mut store, &user, provider)?;
        (
            account,
            owner.to_owned(),
            Network::read(&chat, "requireVpn")?,
        )
    };
    let account = legacy::authorize(app, account, network).await?;
    let kind = text(&account.info, "kind");
    let request = plan(kind, "repo", repo, "")?;
    let routes = &app.turns.routes;
    let raw = account
        .call(routes, network, text(&request, "path"), None, false)
        .await?;
    let found = decode(kind, "repo", repo, &raw)?;
    let url = text(&found, "sshUrl");
    workspace::validate_url(url)?;
    if !zentrale_engine::access::Repository::parse(url).is_some_and(|source| source.is_ssh()) {
        return Err(INVALID.into());
    }
    let scope = accounts::digest(&json!([provider, repo]).to_string());
    let id = format!("native-binding/{agent}/{scope}");
    let mut binding = {
        let mut store = app.store()?;
        app.require(&store.db, headers)?;
        let a = chat::editable(&store.db, &owner, agent)?;
        if Network::read(&a, "requireVpn")? != network {
            return Err("Die Verbindung des Chats wurde geändert. Bitte erneut versuchen.".into());
        }
        if lifecycle::busy(&store.db, agent)? {
            return Err("Halte den Chat an, bevor du eine Git-Quelle verbindest.".into());
        }
        if a["repositories"]
            .as_array()
            .is_some_and(|r| r.len() >= 16 && !r.iter().any(|e| e["url"] == url))
        {
            return Err("Maximal 16 Git-Quellen pro Chat.".into());
        }
        let existing: Option<Value> = store
            .db
            .query_row(&format!("SELECT data {BINDINGS} AND id=?"), [&id], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(record) = existing {
            if record["writable"] != writable
                || record["url"] != url
                || (record["scope"].is_null() && record["compatible"] != compatible)
            {
                return Err("Bitte die bestehende Git-Quelle zuerst entfernen.".into());
            }
            record
        } else {
            let (key, scoped) = if kind == "github" {
                if !url.starts_with("git@github.com:")
                    || store.db.query_row(
                        &format!(
                            "SELECT EXISTS(SELECT 1 {BINDINGS} AND parent_id=? AND data->>'url'=?)"
                        ),
                        params![agent, url],
                        |row| row.get::<_, bool>(0),
                    )?
                {
                    return Err("Diese GitHub-Quelle ist bereits verbunden oder hat eine ungültige SSH-Adresse.".into());
                }
                let secret =
                    identity::repository(&mut store, agent, &scope, true)?.ok_or(chat::GONE)?;
                (identity::repository_public(&secret)?, Some(&scope))
            } else {
                let keys = identity::keys(&mut store, &owner, agent, compatible)?;
                let field = if compatible {
                    "compatiblePublicKey"
                } else {
                    "publicKey"
                };
                (text(&keys, field).to_owned(), None)
            };
            let binding = json!({"id":id,"ownerId":owner,"provider":provider,"repo":repo,
                "publicKey":key,"url":url,"writable":writable,"compatible":compatible,
                "scope":scoped,"network":network});
            store.db.execute(
                "INSERT INTO targets(kind,id,parent_id,data,created_at)
                VALUES('repository_binding',?,?,?,?)",
                params![id, agent, binding, timestamp(&store.db)?],
            )?;
            binding
        }
    };

    if binding["keyId"].is_null() {
        let key = text(&binding, "publicKey");
        let title = format!("Zentrale {agent}");
        let record = account
            .existing_key(routes, network, repo, |r| {
                r["title"] == title && matches_key(text(r, "publicKey"), key)
            })
            .await?;
        let result = if let Some(record) = record {
            record
        } else {
            let input = json!({"title":title,"key":key,"writable":writable});
            let request = plan(kind, "add-key", repo, &input.to_string())?;
            let raw = account
                .call(
                    routes,
                    network,
                    text(&request, "path"),
                    Some(&request["body"]),
                    false,
                )
                .await?;
            decode(kind, "add-key", repo, &raw)?
        };
        if !matches_key(text(&result, "publicKey"), key) || result["writable"] != writable {
            return Err(
                "Der Git-Anbieter hat den Schlüssel oder seine Berechtigung anders bestätigt."
                    .into(),
            );
        }
        binding["keyId"] = result["id"].clone();
        app.store()?.db.execute(
            "UPDATE targets SET data=? WHERE kind='repository_binding' AND id=?",
            params![binding, id],
        )?;
    }
    let store = app.store()?;
    app.require(&store.db, headers)?;
    let mut a = chat::editable(&store.db, &owner, agent)?;
    if Network::read(&a, "requireVpn")? != network || lifecycle::busy(&store.db, agent)? {
        return Err("Der Schlüssel ist eingerichtet. Die Unterhaltung war beim Verbinden beschäftigt. Bitte erneut versuchen.".into());
    }
    change_source(&store.db, &mut a, url, false, writable)?;
    app.permissions.send_replace(());
    app.changed.send_replace(());
    Ok(json!({"attachGitRepository":{"url":url}}))
}

fn change_source(
    db: &Connection,
    a: &mut Value,
    url: &str,
    remove: bool,
    writable: bool,
) -> Result<()> {
    let list = zentrale_engine::access::repositories(
        &a["repositories"].to_string(),
        url,
        remove,
        writable,
    )
    .ok_or(INVALID)?;
    a["repositories"] = serde_json::from_str(&list).map_err(|_| Error::Internal)?;
    if a["repositories"].as_array().is_some_and(|v| v.len() > 16) {
        return Err("Maximal 16 Git-Quellen pro Chat.".into());
    }
    db.execute(
        "UPDATE conversations SET data=? WHERE kind='agent' AND id=?",
        params![&*a, text(a, "id")],
    )?;
    Ok(())
}

pub async fn detach(app: &App, headers: &HeaderMap, input: &Value) -> Result<bool> {
    if input["remove"] != true {
        return Ok(false);
    }
    let _mutation = MUTATIONS.lock().await;
    let agent = input["id"]
        .as_str()
        .unwrap_or_else(|| text(input, "agentId"));
    let url = text(input, "url");
    let (owner, records, network) = {
        let store = app.store()?;
        let user = app.require(&store.db, headers)?;
        let owner = text(&user, "id");
        let chat = chat::editable(&store.db, owner, agent)?;
        let rows = chat::rows(
            &store.db,
            &format!("SELECT data {BINDINGS} AND parent_id=? AND owner_id=? AND data->>'url'=?"),
            params![agent, owner, url],
        )?;
        if rows.is_empty() {
            return Ok(false);
        }
        if lifecycle::busy(&store.db, agent)? {
            return Err("Die Unterhaltung läuft noch.".into());
        }
        (owner.to_owned(), rows, Network::read(&chat, "requireVpn")?)
    };
    for row in records {
        revoke(app, &row, agent, network).await?;
    }
    let store = app.store()?;
    app.require(&store.db, headers)?;
    let mut a = chat::editable(&store.db, &owner, agent)?;
    change_source(&store.db, &mut a, url, true, false)?;
    app.changed.send_replace(());
    app.permissions.send_replace(());
    Ok(true)
}

impl Account {
    async fn existing_key(
        &self,
        routes: &routes::Routes,
        network: Network,
        repo: &str,
        matches: impl Fn(&Value) -> bool,
    ) -> Result<Option<Value>> {
        let kind = text(&self.info, "kind");
        let mut path = text(&plan(kind, "keys", repo, "")?, "path").to_owned();
        for page in 1..=100 {
            let raw = self.call(routes, network, &path, None, false).await?;
            let result = forge::step(kind, "", "keys", repo, "", page, &raw).map_err(|_| FAILED)?;
            if let Some(record) = result["items"]
                .as_array()
                .ok_or(FAILED)?
                .iter()
                .find(|r| matches(r))
            {
                return Ok(Some(record.clone()));
            }
            if !result["path"].is_string() {
                return Ok(None);
            }
            path = text(&result, "path").to_owned();
        }
        Err(FAILED.into())
    }
}

fn matches_key(a: &str, b: &str) -> bool {
    !a.is_empty()
        && !b.is_empty()
        && a.split_ascii_whitespace()
            .take(2)
            .eq(b.split_ascii_whitespace().take(2))
}

fn plan(kind: &str, action: &str, reference: &str, data: &str) -> Result<Value> {
    forge::step(kind, "", action, reference, data, 0, "").map_err(|_| INVALID.into())
}

fn decode(kind: &str, action: &str, reference: &str, raw: &str) -> Result<Value> {
    Ok(forge::step(kind, "", action, reference, "", 1, raw).map_err(|_| FAILED)?["item"].take())
}

async fn revoke(app: &App, record: &Value, agent: &str, network: Network) -> Result<()> {
    let routes = &app.turns.routes;
    let account = {
        let mut store = app.store()?;
        let owner = json!({"id":record["ownerId"]});
        Account::load(&mut store, &owner, text(record, "provider"))?
    };
    let account = legacy::authorize(app, account, network).await?;
    let repo = text(record, "repo");
    let managed = |r: &Value| {
        if record["keyId"].is_number() {
            r["id"] == record["keyId"]
        } else {
            r["title"] == format!("Zentrale {agent}")
                && matches_key(text(r, "publicKey"), text(record, "publicKey"))
        }
    };
    if let Some(key) = account.existing_key(routes, network, repo, managed).await? {
        let id = key["id"].as_i64().ok_or(FAILED)?;
        let request = plan(
            text(&account.info, "kind"),
            "delete-key",
            repo,
            &id.to_string(),
        )?;
        account
            .call(routes, network, text(&request, "path"), None, true)
            .await?;
    }
    let mut store = app.store()?;
    let tx = store.db.transaction()?;
    tx.execute(
        "DELETE FROM targets WHERE kind='repository_binding' AND id=?",
        [text(record, "id")],
    )?;
    if let Some(scope) = record["scope"].as_str() {
        tx.execute(
            "DELETE FROM credential_records WHERE name=?",
            [format!("agent-ssh/{agent}/repo/{scope}")],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn retire(db: &Connection, agent: &str, network: Network) -> Result<()> {
    db.execute(
        "UPDATE targets SET data=json_set(data,'$.network',json(?))
         WHERE kind='repository_binding' AND id GLOB 'native-binding/*' AND parent_id=?",
        params![json!(network), agent],
    )?;
    Ok(())
}

pub async fn clean_retired(app: &App) -> bool {
    let Ok(_mutation) = MUTATIONS.try_lock() else {
        return true;
    };
    let Ok(items) = app.store().and_then(|store| chat::rows(&store.db,
        &format!("SELECT json_set(data,'$.chat',parent_id) {BINDINGS}
            AND NOT EXISTS(SELECT 1 FROM conversations WHERE kind='agent' AND id=targets.parent_id)"), [],
    )) else {
        eprintln!("unable to list retired Git bindings");
        return true;
    };
    let mut pending = false;
    for row in items {
        // Keep the binding available for a later retry on authorization or network failure.
        let Ok(network) = Network::read(&row, "requireVpn") else {
            pending = true;
            continue;
        };
        pending |= revoke(app, &row, text(&row, "chat"), network)
            .await
            .is_err();
    }
    pending
}
