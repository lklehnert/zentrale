//! A single search call sends only the query to the configured provider.
//! DuckDuckGo is used when the administrator has not selected a service.
use crate::{App, Error, Network, Result, Store, endpoint, text};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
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
const MAX_RESULTS: usize = 5;
const MAX_SNIPPET_CHARS: usize = 600;

pub(super) const TOOL: &str = "web_search";

mod duckduckgo;
mod tinfoil;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    query: String,
}

impl Query {
    pub(super) fn parse(raw: &str) -> Option<Self> {
        let mut query: Self = serde_json::from_str(raw).ok()?;
        query.query = query.query.trim().to_owned();
        (!query.query.is_empty()
            && query.query.len() <= 400
            && query.query.split_whitespace().count() <= 75
            && !query.query.chars().any(char::is_control))
        .then_some(query)
    }

    pub(super) fn text(&self) -> &str {
        &self.query
    }
}

fn settings(db: &Connection) -> Result<Value> {
    let saved: Option<Value> = db
        .query_row("SELECT value FROM settings WHERE name=?", [SETTING], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(saved.unwrap_or_else(|| json!({"provider":"duckduckgo"})))
}

pub fn display(db: &Connection) -> Result<Value> {
    let mut state = settings(db)?;
    if state["provider"] == "parallel" {
        state["fast"] = json!(state["fast"] != false);
    }
    state["keySet"] = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM credential_records WHERE name=?)",
            [KEY],
            |r| r.get::<_, bool>(0),
        )?
        .into();
    Ok(state)
}

fn url(raw: &str) -> Option<axum::http::Uri> {
    let uri: axum::http::Uri = raw.parse().ok()?;
    (matches!(uri.scheme_str(), Some("https" | "http"))
        && uri.authority().is_some_and(|a| !a.as_str().contains('@')))
    .then_some(uri)
}

pub fn save(store: &mut Store, input: &Value) -> Result<Value> {
    let provider = text(input, "provider");
    let (state, key) = match provider {
        "duckduckgo" => (json!({"provider":provider}), None),
        "brave" | "parallel" | "tinfoil" => {
            let saved = settings(&store.db)?;
            let raw = text(input, "key").trim();
            let key = if raw.is_empty() && saved["provider"] == provider {
                Zeroizing::new(
                    store
                        .read(KEY)
                        .map_err(|_| Error::Internal)?
                        .ok_or(INVALID)?,
                )
            } else {
                if raw.is_empty() || raw.len() > 2000 || !raw.bytes().all(|c| c.is_ascii_graphic())
                {
                    return Err(INVALID.into());
                }
                Zeroizing::new(raw.as_bytes().to_vec())
            };
            let mut state = json!({"provider":provider});
            if provider == "parallel" {
                let fast = match input.get("fast") {
                    Some(value) => value.as_bool().ok_or(INVALID)?,
                    None => saved["provider"] != "parallel" || saved["fast"] != false,
                };
                state["fast"] = json!(fast);
            }
            (state, Some(key))
        }
        "searxng" => {
            let raw = text(input, "endpoint").trim();
            let uri = url(raw)
                .filter(|uri| {
                    uri.scheme_str() == Some("https") && uri.query().is_none() && raw.len() <= 1024
                })
                .ok_or("Bitte die HTTPS-Adresse des SearXNG-Suchendpunkts eingeben.")?;
            (
                json!({"provider":provider,"endpoint":uri.to_string()}),
                None,
            )
        }
        _ => return Err(INVALID.into()),
    };
    store.with_credential(KEY, key.as_ref().map(|bytes| bytes.as_slice()), |db| {
        db.execute(
            "INSERT INTO settings (name,value) VALUES (?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
            params![SETTING, state],
        )?;
        Ok(())
    }).map_err(|_| Error::Internal)?;
    display(&store.db)
}

pub async fn execute(app: &App, network: Network, query: &Query) -> Result<Value> {
    let search = {
        let mut store = app.store()?;
        Search::load(&mut store)?
    };
    if search.provider == "tinfoil" {
        let key = search.key()?.ok_or(INVALID)?;
        let result = tokio::time::timeout(
            Duration::from_secs(40),
            tinfoil::call(&app.turns.routes, network, key, query.text()),
        )
        .await
        .ok()
        .and_then(std::result::Result::ok)
        .ok_or("Die geprüfte Tinfoil-Verbindung oder Suche ist fehlgeschlagen.")?;
        return search.output(&result);
    }
    let mut cmd = search.command()?;
    let _tunnel = app
        .turns
        .routes
        .bind(network, &mut cmd)
        .await
        .map_err(|_| "Die Websuche hat keine verfügbare Netzwerkroute.")?;
    search.run(cmd, query).await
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
        let provider = text(&saved, "provider").to_owned();
        let address = match provider.as_str() {
            "duckduckgo" => DUCKDUCKGO,
            "brave" => BRAVE,
            "parallel" => PARALLEL_EU,
            "tinfoil" => "", // The verified SDK configures the destination.
            "searxng" => text(&saved, "endpoint"),
            _ => return Err(INVALID.into()),
        }
        .to_owned();
        let key = if matches!(provider.as_str(), "brave" | "parallel" | "tinfoil") {
            Some(Zeroizing::new(
                store
                    .read(KEY)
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
            fast: saved["fast"] != false,
        })
    }

    fn key(&self) -> Result<Option<&str>> {
        self.key
            .as_ref()
            .map(|key| std::str::from_utf8(key))
            .transpose()
            .map_err(|_| Error::Internal)
    }

    fn output(&self, value: &Value) -> Result<Value> {
        Ok(json!({"provider":self.provider, "results":results(&self.provider, value)?}))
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

    async fn run(&self, mut cmd: Command, query: &Query) -> Result<Value> {
        let mut child = cmd.spawn().map_err(|_| FAILED)?;
        let body = if self.provider == "parallel" {
            let mode = if self.fast { "fast" } else { "basic" };
            serde_json::to_vec(&json!({"search_queries":[query.query],"mode":mode,
                "advanced_settings":{"max_results":MAX_RESULTS},
                "max_chars_total":MAX_RESULTS * MAX_SNIPPET_CHARS}))
            .map_err(|_| Error::Internal)?
        } else {
            query.query.as_bytes().to_vec()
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
            let results = duckduckgo::parse(std::str::from_utf8(&bytes).map_err(|_| FAILED)?)?;
            return Ok(json!({"provider":self.provider, "results":results}));
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| FAILED)?;
        self.output(&value)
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
