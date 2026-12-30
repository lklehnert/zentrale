//! Send search terms to the configured provider and optionally preload results.
//! DuckDuckGo is used when the administrator has not selected a service.
use super::fetch;
use crate::{App, Error, Network, Result, Store, endpoint, text};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    task::JoinSet,
};
use zeroize::Zeroizing;

const SETTING: &str = "native_web_search";
const KEY: &str = "native/search/key";
const BRAVE: &str = "https://api.search.brave.com/res/v1/web/search";
// Parallel applies zero data retention for search on its EU endpoint.
const PARALLEL_EU: &str = "https://eu.parallel.ai/v1/search";
const DUCKDUCKGO: &str = "https://html.duckduckgo.com/html/";
const INVALID: &str = "Ungültige Einstellungen für die Websuche.";
const FAILED: &str = "Der Suchanbieter konnte die Anfrage nicht beantworten.";
pub(super) const UNAVAILABLE: &str = "Web search is unavailable.";
const MAX_RESULTS: usize = 5;
const MAX_SNIPPET_CHARS: usize = 600;
pub(super) const MAX_QUERIES: usize = 5;

pub(super) const TOOL: &str = "web_search";

mod duckduckgo;
mod tinfoil;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    query: Option<String>,
    queries: Option<Vec<String>>,
    #[serde(default)]
    fetch: usize,
}

pub struct Query {
    terms: Vec<String>,
    batch: bool,
    fetch: usize,
}

impl Query {
    pub(super) fn parse(raw: &str) -> Option<Self> {
        let Arguments {
            query,
            queries,
            fetch,
        } = serde_json::from_str(raw).ok()?;
        let batch = queries.is_some();
        let mut terms = match (query, queries) {
            (Some(query), None) => vec![query],
            (None, Some(queries)) => queries,
            _ => return None,
        };
        if !(1..=MAX_QUERIES).contains(&terms.len()) || fetch > fetch::MAX_URLS {
            return None;
        }
        for term in &mut terms {
            *term = term.trim().to_owned();
            if term.is_empty()
                || term.len() > 400
                || term.split_whitespace().count() > 75
                || term.chars().any(char::is_control)
            {
                return None;
            }
        }
        Some(Self {
            terms,
            batch,
            fetch,
        })
    }

    pub(super) fn arguments(&self) -> Value {
        let mut args = if self.batch {
            json!({"queries":self.terms})
        } else {
            json!({"query":self.terms[0]})
        };
        if self.fetch > 0 {
            args["fetch"] = self.fetch.into();
        }
        args
    }
}

#[derive(Deserialize, Serialize)]
struct Settings {
    provider: String,
    #[serde(default)]
    profiles: BTreeMap<String, Profile>,
}

#[derive(Default, Deserialize, Serialize)]
struct Profile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fast: Option<bool>,
    // Older databases associate their one API key with the selected provider.
    #[serde(default)]
    legacy_key: bool,
}

fn settings(db: &Connection) -> Result<Settings> {
    let saved: Option<Value> = db
        .query_row("SELECT value FROM settings WHERE name=?", [SETTING], |r| {
            r.get(0)
        })
        .optional()?;
    let saved = saved.unwrap_or_else(|| json!({"provider":"duckduckgo"}));
    let mut state: Settings = serde_json::from_value(saved.clone()).map_err(|_| Error::Internal)?;
    if saved.get("profiles").is_none() && state.provider != "duckduckgo" {
        state.profiles.insert(
            state.provider.clone(),
            Profile {
                endpoint: saved["endpoint"].as_str().map(str::to_owned),
                fast: saved["fast"].as_bool(),
                legacy_key: needs_key(&state.provider),
            },
        );
    }
    Ok(state)
}

fn needs_key(provider: &str) -> bool {
    matches!(provider, "brave" | "parallel" | "tinfoil")
}

fn credential(provider: &str, profile: &Profile) -> String {
    if profile.legacy_key {
        KEY.into()
    } else {
        format!("{KEY}/{provider}")
    }
}

fn describe(db: &Connection, provider: &str, profile: &Profile) -> Result<Value> {
    let key_set = needs_key(provider)
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM credential_records WHERE name=?)",
            [credential(provider, profile)],
            |r| r.get::<_, bool>(0),
        )?;
    let mut view = json!({"provider":provider,"keySet":key_set});
    if provider == "parallel" {
        view["fast"] = json!(profile.fast.unwrap_or(true));
    }
    if let Some(endpoint) = &profile.endpoint {
        view["endpoint"] = json!(endpoint);
    }
    Ok(view)
}

pub fn display(db: &Connection, include_providers: bool) -> Result<Value> {
    let state = settings(db)?;
    let default = Profile::default();
    let mut active = describe(
        db,
        &state.provider,
        state.profiles.get(&state.provider).unwrap_or(&default),
    )?;
    if include_providers {
        let providers = state
            .profiles
            .iter()
            .map(|(provider, profile)| describe(db, provider, profile))
            .collect::<Result<Vec<_>>>()?;
        active["providers"] = json!(providers);
    }
    Ok(active)
}

fn url(raw: &str) -> Option<axum::http::Uri> {
    let uri: axum::http::Uri = raw.parse().ok()?;
    (matches!(uri.scheme_str(), Some("https" | "http"))
        && uri.authority().is_some_and(|a| !a.as_str().contains('@')))
    .then_some(uri)
}

pub fn save(store: &mut Store, input: &Value) -> Result<Value> {
    let provider = text(input, "provider");
    let mut state = settings(&store.db)?;
    let action = text(input, "action");
    match action {
        "activate" => {
            if provider != "duckduckgo" {
                let profile = state.profiles.get(provider).ok_or(INVALID)?;
                if needs_key(provider) && describe(&store.db, provider, profile)?["keySet"] != true
                {
                    return Err(INVALID.into());
                }
            }
            state.provider = provider.into();
            let value = serde_json::to_value(state).map_err(|_| Error::Internal)?;
            write_settings(&store.db, &value)?;
        }
        "remove" => {
            if let Some(profile) = state.profiles.remove(provider) {
                if state.provider == provider {
                    state.provider = "duckduckgo".into();
                }
                write_profile(store, state, &credential(provider, &profile), None)?;
            }
        }
        "" | "configure" => {
            if action.is_empty() {
                state.provider = provider.into();
            }
            if provider == "duckduckgo" && action.is_empty() {
                let value = serde_json::to_value(state).map_err(|_| Error::Internal)?;
                write_settings(&store.db, &value)?;
            } else {
                configure(store, state, provider, input)?;
            }
        }
        _ => return Err(INVALID.into()),
    }
    display(&store.db, false)
}

fn configure(store: &mut Store, mut state: Settings, provider: &str, input: &Value) -> Result<()> {
    let mut profile = state.profiles.remove(provider).unwrap_or_default();
    let name = credential(provider, &profile);
    let key = match provider {
        "brave" | "parallel" | "tinfoil" => {
            let raw = text(input, "key").trim();
            let key = if raw.is_empty() {
                Zeroizing::new(
                    store
                        .read(&name)
                        .map_err(|_| Error::Internal)?
                        .ok_or(INVALID)?,
                )
            } else {
                if raw.len() > 2000 || !raw.bytes().all(|c| c.is_ascii_graphic()) {
                    return Err(INVALID.into());
                }
                Zeroizing::new(raw.as_bytes().to_vec())
            };
            if provider == "parallel"
                && let Some(value) = input.get("fast")
            {
                profile.fast = Some(value.as_bool().ok_or(INVALID)?);
            }
            Some(key)
        }
        "searxng" => {
            let raw = text(input, "endpoint").trim();
            let uri = url(raw)
                .filter(|uri| {
                    uri.scheme_str() == Some("https") && uri.query().is_none() && raw.len() <= 1024
                })
                .ok_or("Bitte die HTTPS-Adresse des SearXNG-Suchendpunkts eingeben.")?;
            profile.endpoint = Some(uri.to_string());
            None
        }
        _ => return Err(INVALID.into()),
    };
    state.profiles.insert(provider.into(), profile);
    write_profile(store, state, &name, key.as_deref().map(Vec::as_slice))
}

fn write_settings(db: &Connection, state: &Value) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO settings (name,value) VALUES (?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
        params![SETTING, state],
    )?;
    Ok(())
}

fn write_profile(store: &mut Store, state: Settings, name: &str, key: Option<&[u8]>) -> Result<()> {
    let value = serde_json::to_value(state).map_err(|_| Error::Internal)?;
    store
        .with_credential(name, key, |db| Ok(write_settings(db, &value)?))
        .map_err(|_| Error::Internal)
}

pub(crate) async fn execute(
    app: &App,
    network: Network,
    query: &Query,
    pages: &mut fetch::Cache,
) -> Result<Value> {
    let search = {
        let mut store = app.store()?;
        Search::load(&mut store)?
    };
    let provider = search.provider.clone();
    let mut output = if !query.batch {
        json!({"provider":provider,"results":search.request(app, network, &query.terms[0]).await?})
    } else {
        let search = Arc::new(search);
        let mut pending = JoinSet::new();
        for (index, term) in query.terms.iter().cloned().enumerate() {
            let (app, search) = (app.clone(), search.clone());
            pending.spawn(async move {
                let result = match search.request(&app, network, &term).await {
                    Ok(results) => json!({"query":term,"results":results}),
                    Err(_) => json!({"query":term,"error":UNAVAILABLE}),
                };
                (index, result)
            });
        }
        let mut groups = vec![Value::Null; query.terms.len()];
        while let Some(done) = pending.join_next().await {
            let (index, result) = done.map_err(|_| Error::Internal)?;
            groups[index] = result;
        }
        json!({"provider":provider,"queries":groups})
    };
    if query.fetch > 0 {
        let groups: Vec<_> = match output["queries"].as_array() {
            Some(groups) => groups
                .iter()
                .filter_map(|group| group["results"].as_array())
                .collect(),
            None => output["results"].as_array().into_iter().collect(),
        };
        // Take the top hit from each query before taking lower-ranked hits.
        let urls = (0..MAX_RESULTS)
            .flat_map(|rank| {
                groups
                    .iter()
                    .filter_map(move |group| group.get(rank)?.get("url")?.as_str())
            })
            .map(str::to_owned)
            .collect();
        let prefetched = pages.prefetch(app, network, urls, query.fetch).await;
        output["pages"] = Value::Array(prefetched);
    }
    Ok(output)
}

struct Search {
    provider: String,
    address: String,
    key: Option<Zeroizing<Vec<u8>>>,
    fast: bool,
}

impl Search {
    fn load(store: &mut Store) -> Result<Self> {
        let saved = settings(&store.db)?;
        let provider = saved.provider;
        let default = Profile::default();
        let profile = saved.profiles.get(&provider).unwrap_or(&default);
        let address = match provider.as_str() {
            "duckduckgo" => DUCKDUCKGO,
            "brave" => BRAVE,
            "parallel" => PARALLEL_EU,
            "tinfoil" => "", // The verified SDK configures the destination.
            "searxng" => profile.endpoint.as_deref().ok_or(INVALID)?,
            _ => return Err(INVALID.into()),
        }
        .to_owned();
        let key = if needs_key(&provider) {
            Some(Zeroizing::new(
                store
                    .read(&credential(&provider, profile))
                    .map_err(|_| Error::Internal)?
                    .ok_or(INVALID)?,
            ))
        } else {
            None
        };
        Ok(Self {
            provider,
            address,
            key,
            fast: profile.fast.unwrap_or(true),
        })
    }

    fn key(&self) -> Result<Option<&str>> {
        self.key
            .as_ref()
            .map(|key| std::str::from_utf8(key))
            .transpose()
            .map_err(|_| Error::Internal)
    }

    async fn request(&self, app: &App, network: Network, term: &str) -> Result<Vec<Value>> {
        if self.provider == "tinfoil" {
            let key = self.key()?.ok_or(INVALID)?;
            let result = tokio::time::timeout(
                Duration::from_secs(40),
                tinfoil::call(&app.turns.routes, network, key, term),
            )
            .await
            .ok()
            .and_then(std::result::Result::ok)
            .ok_or("Die geprüfte Tinfoil-Verbindung oder Suche ist fehlgeschlagen.")?;
            return results(&self.provider, &result);
        }
        let mut cmd = self.command()?;
        let _tunnel = app
            .turns
            .routes
            .bind(network, &mut cmd)
            .await
            .map_err(|_| "Die Websuche hat keine verfügbare Netzwerkroute.")?;
        self.run(cmd, term).await
    }

    fn command(&self) -> Result<Command> {
        let header = match self.provider.as_str() {
            "brave" => Some(("X-Subscription-Token", self.key()?.ok_or(INVALID)?)),
            "parallel" => Some(("x-api-key", self.key()?.ok_or(INVALID)?)),
            "tinfoil" => return Err(Error::Internal),
            _ => None,
        };
        let mut cmd = endpoint::curl(header).map_err(|_| FAILED)?;
        cmd.args([
            "--proto",
            "=https",
            "--max-time",
            "25",
            "--max-filesize",
            "1048576",
        ]);
        if self.provider == "parallel" {
            cmd.args([
                "--header",
                "Content-Type: application/json",
                "--data-binary",
                "@-",
            ]);
        } else {
            cmd.args(["--get", "--data-urlencode", "q@-"]);
            match self.provider.as_str() {
                "brave" => cmd
                    .arg("--data")
                    .arg(format!("count={MAX_RESULTS}&text_decorations=false")),
                "searxng" => cmd.args(["--data", "format=json&categories=general"]),
                _ => &mut cmd,
            };
        }
        cmd.args(["--url", &self.address]).stdin(Stdio::piped());
        Ok(cmd)
    }

    async fn run(&self, mut cmd: Command, term: &str) -> Result<Vec<Value>> {
        let mut child = cmd.spawn().map_err(|_| FAILED)?;
        let body = if self.provider == "parallel" {
            let mode = if self.fast { "fast" } else { "basic" };
            serde_json::to_vec(&json!({"search_queries":[term],"mode":mode,
                "advanced_settings":{"max_results":MAX_RESULTS},
                "max_chars_total":MAX_RESULTS * MAX_SNIPPET_CHARS}))
            .map_err(|_| Error::Internal)?
        } else {
            term.as_bytes().to_vec()
        };
        child
            .stdin
            .take()
            .ok_or(Error::Internal)?
            .write_all(&body)
            .await
            .map_err(|_| FAILED)?;
        let mut bytes = Vec::new();
        child
            .stdout
            .take()
            .ok_or(Error::Internal)?
            .take(1_048_577)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| FAILED)?;
        if bytes.len() > 1_048_576 || !child.wait().await.map_err(|_| FAILED)?.success() {
            return Err(FAILED.into());
        }
        if self.provider == "duckduckgo" {
            return duckduckgo::parse(std::str::from_utf8(&bytes).map_err(|_| FAILED)?);
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| FAILED)?;
        results(&self.provider, &value)
    }
}

fn results(provider: &str, value: &Value) -> Result<Vec<Value>> {
    let (entries, snippet) = if provider == "brave" {
        (&value["web"]["results"], "description")
    } else {
        (&value["results"], "content")
    };
    let entries = entries.as_array().ok_or(FAILED)?;
    Ok(entries
        .iter()
        .filter_map(|entry| {
            let snippet = if provider == "parallel" {
                entry["excerpts"]
                    .as_array()
                    .and_then(|v| v.first())
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            } else {
                text(entry, snippet)
            };
            result(text(entry, "title"), text(entry, "url"), snippet)
        })
        .take(MAX_RESULTS)
        .collect())
}

fn result(title: &str, link: &str, snippet: &str) -> Option<Value> {
    if title.trim().is_empty() || link.len() > 4096 || url(link).is_none() {
        return None;
    }
    Some(json!({
        "title":title.trim().chars().take(240).collect::<String>(),
        "url":link,
        "snippet":snippet.trim().chars().take(MAX_SNIPPET_CHARS).collect::<String>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_bounded_query_batches_and_prefetch_counts() {
        let query = Query::parse(r#"{"queries":["  first  ","second"],"fetch":3}"#).unwrap();
        assert_eq!(
            query.arguments(),
            json!({"queries":["first","second"],"fetch":3})
        );
        assert!(
            Query::parse(
                &json!({"queries":vec!["search"; MAX_QUERIES],"fetch":fetch::MAX_URLS}).to_string()
            )
            .is_some()
        );
        assert!(
            Query::parse(&json!({"queries":vec!["search"; MAX_QUERIES + 1]}).to_string()).is_none()
        );
        assert!(
            Query::parse(&json!({"query":"search","fetch":fetch::MAX_URLS + 1}).to_string())
                .is_none()
        );
        assert!(Query::parse(r#"{"query":"one","queries":["two"]}"#).is_none());
        assert!(Query::parse(r#"{"queries":["valid"," "]}"#).is_none());
    }

    #[test]
    fn switching_providers_preserves_legacy_and_new_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("db.sqlite");
        let open = || Store::new(crate::database::prepare(&path).unwrap(), &path, false).unwrap();
        let mut store = open();
        store
            .with_credential(KEY, Some(b"legacy-parallel"), |db| {
                Ok(write_settings(
                    db,
                    &json!({"provider":"parallel","fast":false}),
                )?)
            })
            .unwrap();
        assert_eq!(
            Search::load(&mut store).unwrap().key().unwrap(),
            Some("legacy-parallel")
        );

        save(
            &mut store,
            &json!({"action":"configure","provider":"tinfoil","key":"new-tinfoil"}),
        )
        .unwrap();
        assert_eq!(
            display(&store.db, false).unwrap(),
            json!({"provider":"parallel","fast":false,"keySet":true})
        );
        assert_eq!(
            display(&store.db, true).unwrap()["providers"],
            json!([
                {"provider":"parallel","fast":false,"keySet":true},
                {"provider":"tinfoil","keySet":true}
            ])
        );
        save(
            &mut store,
            &json!({"action":"activate","provider":"tinfoil"}),
        )
        .unwrap();
        drop(store);

        let mut store = open();
        assert_eq!(
            Search::load(&mut store).unwrap().key().unwrap(),
            Some("new-tinfoil")
        );
        save(
            &mut store,
            &json!({"action":"activate","provider":"parallel"}),
        )
        .unwrap();
        let parallel = Search::load(&mut store).unwrap();
        assert_eq!(parallel.key().unwrap(), Some("legacy-parallel"));
        assert_eq!(parallel.address, PARALLEL_EU);
        assert!(!parallel.fast);
        assert!(save(&mut store, &json!({"action":"activate","provider":"brave"})).is_err());

        save(
            &mut store,
            &json!({"action":"remove","provider":"parallel"}),
        )
        .unwrap();
        assert_eq!(Search::load(&mut store).unwrap().provider, "duckduckgo");
        assert!(store.read(KEY).unwrap().is_none());
        save(
            &mut store,
            &json!({"action":"activate","provider":"tinfoil"}),
        )
        .unwrap();
        assert_eq!(
            Search::load(&mut store).unwrap().key().unwrap(),
            Some("new-tinfoil")
        );
    }

    #[test]
    fn search_results_share_a_bounded_shape() {
        for (provider, raw) in [
            ("brave",br#"{"web":{"results":[{"title":"Test","url":"https://example.test/","description":"Example"},{"title":"Unsafe","url":"javascript:alert(1)"}]}}"#.as_slice()),
            ("searxng",br#"{"results":[{"title":"Test","url":"https://example.test/","content":"Example"},{"title":"Unsafe","url":"https://user@example.test/"}]}"#.as_slice()),
            ("parallel",br#"{"results":[{"title":"Test","url":"https://example.test/","excerpts":["Example"]}]}"#.as_slice()),
            ("tinfoil",br#"{"results":[{"title":"Test","url":"https://example.test/","content":"Example"}]}"#.as_slice()),
        ] {
            assert_eq!(results(provider, &serde_json::from_slice(raw).unwrap()).unwrap(), [json!({"title":"Test","url":"https://example.test/","snippet":"Example"})]);
        }
        let entry = json!({"title":"Test","url":"https://example.test/","excerpts":["Example"]});
        let over_limit = json!({"results":vec![entry; MAX_RESULTS + 1]});
        assert_eq!(results("parallel", &over_limit).unwrap().len(), MAX_RESULTS);
        assert!(Query::parse(r#"{"query":"  web search  "}"#).is_some());
        assert!(Query::parse(r#"{"query":"x\ny"}"#).is_none());
        assert!(Query::parse(r#"{"query":"test","endpoint":"https://example.test"}"#).is_none());
    }
}
