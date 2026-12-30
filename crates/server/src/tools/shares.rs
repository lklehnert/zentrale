//! Provider-neutral file share tools. The server selects the connector and
//! resolves the chat owner's identity for each operation.
use super::{Activity, Attachment};
use crate::{App, Error, Network, Result, config, domainshare};
use domainshare::client::{Client, EXCERPT, TEXT_FILE_LIMIT};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
use tokio::task::JoinSet;

const LIST: &str = "share_list";
const DIRECTORY: &str = "share_directory";
const SEARCH: &str = "share_search";
const READ: &str = "share_read";
const DOWNLOAD: &str = "share_download";
const DENIED: &str = "Diese Dateifreigabe ist nicht verfügbar.";
const MAX_QUERIES: usize = 5;
const MAX_PATHS: usize = 15;

pub fn declare(list: &mut Value) {
    let list = list.as_array_mut().unwrap();
    let string = |description: &str| json!({"type":"string","description":description});
    let share = string("ID from share_list");
    let path = string("Share-relative path");
    for (name, description, properties, required) in [
        (
            LIST,
            "List the internal file shares available for this chat when the user asks for an internal source.",
            json!({}),
            json!([]),
        ),
        (
            DIRECTORY,
            "List a directory or the share root. Pass nextCursor back to continue.",
            json!({"shareId":share,"path":path,"cursor":string("Optional nextCursor")}),
            json!(["shareId", "path"]),
        ),
        (
            SEARCH,
            "Search a specific internal share. Pass query or queries. Terms within each query are combined with AND. Batch independent alternatives and use a single query with nextCursor to continue a result page.",
            json!({"shareId":share,"query":string("Search terms"),"cursor":string("Optional nextCursor for the same single query"),
                "queries":{"type":"array","minItems":1,"maxItems":MAX_QUERIES,"items":{"type":"string","maxLength":1024}}}),
            json!(["shareId"]),
        ),
        (
            READ,
            "Read UTF-8 text or extract the text layer of an original PDF. Pass path or batch independent paths. Prefer textPath returned by search to include indexed OCR. Use nextOffset with the returned path for further excerpts. An indexState of ocr or ocr-failed means scanned text may be missing.",
            json!({"shareId":share,"path":path,"offset":{"type":"integer","minimum":0,"maximum":TEXT_FILE_LIMIT},
                "paths":{"type":"array","minItems":1,"maxItems":MAX_PATHS,"items":{"type":"string","maxLength":4096}},
                "limit":{"type":"integer","minimum":1,"maximum":EXCERPT}}),
            json!(["shareId"]),
        ),
        (
            DOWNLOAD,
            "Attach the original share file to this conversation for the user to download. Use the original path.",
            json!({"shareId":share,"path":path}),
            json!(["shareId", "path"]),
        ),
    ] {
        let mut parameters = json!({"type":"object","properties":properties,"required":required,"additionalProperties":false});
        match name {
            SEARCH => {
                parameters["anyOf"] = json!([{"required":["query"]},{"required":["queries"]}])
            }
            READ => parameters["anyOf"] = json!([{"required":["path"]},{"required":["paths"]}]),
            _ => (),
        }
        list.push(json!({"type":"function","function":{"name":name,"description":description,"parameters":parameters}}));
    }
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Arguments {
    share_id: String,
    path: String,
    paths: Option<Vec<String>>,
    query: String,
    queries: Option<Vec<String>>,
    cursor: String,
    offset: Option<usize>,
    limit: Option<usize>,
}

pub struct Call {
    kind: &'static str,
    args: Arguments,
}

impl Call {
    pub fn parse(name: &str, raw: &str) -> Option<Self> {
        let kind = [LIST, DIRECTORY, SEARCH, READ, DOWNLOAD]
            .into_iter()
            .find(|&n| n == name)?;
        let keys: &[&str] = match kind {
            LIST => &[],
            DIRECTORY => &["shareId", "path", "cursor"],
            SEARCH => &["shareId", "query", "queries", "cursor"],
            READ => &["shareId", "path", "paths", "offset", "limit"],
            DOWNLOAD => &["shareId", "path"],
            _ => return None,
        };
        let v: Value = serde_json::from_str(raw).ok()?;
        if !v
            .as_object()?
            .keys()
            .all(|key| keys.contains(&key.as_str()))
        {
            return None;
        }
        let single_query = v.get("query").is_some();
        let single_path = v.get("path").is_some();
        let args: Arguments = serde_json::from_value(v).ok()?;
        let valid_query = |query: &str| {
            !query.trim().is_empty() && query.len() <= 1024 && !query.chars().any(char::is_control)
        };
        let valid_search = || match &args.queries {
            Some(queries) => {
                !single_query
                    && args.cursor.is_empty()
                    && (1..=MAX_QUERIES).contains(&queries.len())
                    && queries.iter().all(|query| valid_query(query))
            }
            None => valid_query(&args.query),
        };
        if (kind != LIST && !config::valid_id(&args.share_id))
            || args.path.len() > 4096
            || args.cursor.len() > if kind == DIRECTORY { 1024 } else { 8192 }
            || (kind == SEARCH && !valid_search())
            || args.paths.as_ref().is_some_and(|paths| {
                single_path
                    || !(1..=MAX_PATHS).contains(&paths.len())
                    || paths
                        .iter()
                        .any(|path| path.trim().is_empty() || path.len() > 4096)
            })
            || args.offset.is_some_and(|offset| offset > TEXT_FILE_LIMIT)
            || args
                .limit
                .is_some_and(|limit| !(1..=EXCERPT).contains(&limit))
        {
            return None;
        }
        Some(Self { kind, args })
    }

    pub async fn execute(
        self,
        app: &App,
        agent: Option<&str>,
        network: Network,
    ) -> (Value, Activity) {
        let result = match agent {
            Some(agent) => self.run(app, agent, network).await,
            None => Err(DENIED.into()),
        };
        let arguments = self.activity_arguments();
        match result {
            Ok((output, file)) => {
                let mut success = true;
                let content = match self.kind {
                    LIST => count(&output["shares"]),
                    DIRECTORY => count(&output["entries"]),
                    SEARCH if let Some(queries) = output["queries"].as_array() => {
                        success = queries.iter().any(|entry| entry["error"].is_null());
                        json!({"count":queries.iter().filter_map(|entry| entry["items"].as_array()).map(Vec::len).sum::<usize>()})
                    }
                    SEARCH => count(&output["items"]),
                    READ if let Some(files) = output["files"].as_array() => {
                        let count = files
                            .iter()
                            .filter(|entry| entry["error"].is_null())
                            .count();
                        success = count > 0;
                        json!({"count":count,"requested":files.len()})
                    }
                    DOWNLOAD => json!("delivered"),
                    _ => json!("completed"),
                };
                let summary = json!({"name":self.kind,"arguments":arguments.to_string(),
                    "content":content,"success":success,"network":self.kind!=LIST});
                (output, Activity { summary, file })
            }
            Err(error) => Activity::failed(self.kind, arguments, error.message()),
        }
    }

    fn activity_arguments(&self) -> Value {
        let args = &self.args;
        match self.kind {
            SEARCH if let Some(queries) = &args.queries => {
                json!({"shareId":args.share_id,"queries":queries.iter().map(|query| query.trim()).collect::<Vec<_>>()})
            }
            SEARCH => json!({"shareId":args.share_id,"query":args.query.trim()}),
            READ if let Some(paths) = &args.paths => json!({"shareId":args.share_id,"paths":paths}),
            DIRECTORY | READ => json!({"shareId":args.share_id,"path":args.path}),
            DOWNLOAD => {
                json!({"shareId":args.share_id,"name":args.path.rsplit('/').next().unwrap_or_default()})
            }
            _ => json!({}),
        }
    }

    async fn run(
        &self,
        app: &App,
        agent: &str,
        network: Network,
    ) -> Result<(Value, Option<Attachment>)> {
        if self.kind == LIST {
            let store = app.store()?;
            let (owner, _) = domainshare::owner(&store.db, agent)?;
            return Ok((
                json!({"shares":domainshare::available(&store.db, &owner)?}),
                None,
            ));
        }
        let args = &self.args;
        let client = {
            let mut store = app.store()?;
            Arc::new(domainshare::connection(&mut store, agent, &args.share_id)?)
        };
        let routes = &app.turns.routes;
        let result = match self.kind {
            DIRECTORY => (
                client
                    .list(routes, network, &args.path, &args.cursor)
                    .await?,
                None,
            ),
            SEARCH if let Some(queries) = &args.queries => {
                let results = batch(app, &client, network, queries, None).await?;
                (json!({"queries":results}), None)
            }
            SEARCH => (
                client
                    .search(routes, network, args.query.trim(), &args.cursor)
                    .await?,
                None,
            ),
            READ if let Some(paths) = &args.paths => {
                let offset = args.offset.unwrap_or(0);
                let limit = args.limit.unwrap_or(4096).min(4 * EXCERPT / paths.len());
                let results = batch(app, &client, network, paths, Some((offset, limit))).await?;
                (json!({"files":results}), None)
            }
            READ => (
                client
                    .read(
                        routes,
                        network,
                        &args.path,
                        args.offset.unwrap_or(0),
                        args.limit.unwrap_or(4096),
                    )
                    .await?,
                None,
            ),
            DOWNLOAD => {
                let name = args
                    .path
                    .rsplit('/')
                    .next()
                    .filter(|name| super::delivery::valid(name))
                    .ok_or("Ungültiger Dateiname.")?;
                let directory = app
                    .store()?
                    .db
                    .path()
                    .and_then(|path| Path::new(path).parent())
                    .ok_or(Error::Internal)?
                    .to_owned();
                let data = client
                    .download(routes, network, &args.path, &directory)
                    .await?;
                (
                    json!({"name":name,"size":data.size}),
                    Some(Attachment::Staged {
                        name: name.into(),
                        data,
                    }),
                )
            }
            _ => return Err(Error::Internal),
        };
        let mut store = app.store()?;
        if !client.matches(&domainshare::connection(&mut store, agent, &args.share_id)?) {
            return Err(DENIED.into());
        }
        Ok(result)
    }
}

async fn batch(
    app: &App,
    client: &Arc<Client>,
    network: Network,
    items: &[String],
    excerpt: Option<(usize, usize)>,
) -> Result<Vec<Value>> {
    let mut results = vec![Value::Null; items.len()];
    let mut remaining = items.iter().cloned().enumerate();
    let mut pending = JoinSet::new();
    loop {
        for (index, item) in remaining.by_ref().take(MAX_QUERIES - pending.len()) {
            let (app, client) = (app.clone(), client.clone());
            pending.spawn(async move {
                let routes = &app.turns.routes;
                let entry = if let Some((offset, limit)) = excerpt {
                    batch_entry(
                        "requestedPath",
                        &item,
                        client.read(routes, network, &item, offset, limit).await,
                    )
                } else {
                    let query = item.trim();
                    batch_entry(
                        "query",
                        query,
                        client.search(routes, network, query, "").await,
                    )
                };
                (index, entry)
            });
        }
        let Some(done) = pending.join_next().await else {
            break;
        };
        let (index, entry) = done.map_err(|_| Error::Internal)?;
        results[index] = entry;
    }
    Ok(results)
}

fn batch_entry(key: &str, item: &str, result: Result<Value>) -> Value {
    let mut entry = result.unwrap_or_else(|error| json!({"error":error.message()}));
    entry[key] = json!(item);
    entry
}

fn count(items: &Value) -> Value {
    items
        .as_array()
        .map_or_else(|| json!("completed"), |items| json!({"count":items.len()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batches_keep_one_share_and_individual_results() {
        let search =
            Call::parse(SEARCH, r#"{"shareId":"share","queries":[" one ","two"]}"#).unwrap();
        assert_eq!(
            search.activity_arguments(),
            json!({"shareId":"share","queries":["one","two"]})
        );
        assert!(
            Call::parse(
                SEARCH,
                r#"{"shareId":"share","queries":["one"],"cursor":"previous"}"#
            )
            .is_none()
        );
        assert!(
            Call::parse(
                SEARCH,
                &json!({"shareId":"share","queries":vec!["query"; MAX_QUERIES + 1]}).to_string()
            )
            .is_none()
        );
        let paths = vec!["source/note.txt"; MAX_PATHS];
        assert!(Call::parse(READ, &json!({"shareId":"share","paths":paths}).to_string()).is_some());
        assert!(
            Call::parse(
                READ,
                &json!({"shareId":"share","paths":vec!["source/note.txt"; MAX_PATHS + 1]})
                    .to_string()
            )
            .is_none()
        );
        assert!(
            Call::parse(
                READ,
                r#"{"shareId":"share","path":"source/one","paths":["source/two"]}"#
            )
            .is_none()
        );
        assert_eq!(
            batch_entry(
                "requestedPath",
                "@document/example",
                Ok(json!({"path":"source/file","nextOffset":8}))
            ),
            json!({"requestedPath":"@document/example","path":"source/file","nextOffset":8})
        );
    }

    #[test]
    fn a_share_tool_cannot_choose_credentials_or_an_account() {
        assert!(Call::parse(LIST, "{}").is_some());
        assert!(Call::parse(LIST, r#"{"username":"alice"}"#).is_none());
        assert!(
            Call::parse(
                SEARCH,
                r#"{"shareId":"share","query":"notes","token":"fake"}"#
            )
            .is_none()
        );
        assert!(
            Call::parse(
                DOWNLOAD,
                r#"{"shareId":"share","path":"source/note.txt","endpoint":"https://other.invalid"}"#
            )
            .is_none()
        );
        assert!(
            Call::parse(
                READ,
                r#"{"shareId":"share","path":"source/note.txt","limit":8193}"#
            )
            .is_none()
        );
        assert!(
            Call::parse(
                READ,
                r#"{"shareId":"share","path":"source/note.txt","limit":8192}"#
            )
            .is_some()
        );
    }

    #[test]
    fn activity_keeps_only_the_displayed_share_arguments() {
        let search = Call::parse(
            SEARCH,
            r#"{"shareId":"share","query":"  älterer Auftrag  ","cursor":"internal-marker"}"#,
        )
        .unwrap();
        assert_eq!(
            search.activity_arguments(),
            json!({"shareId":"share","query":"älterer Auftrag"})
        );
        let read = Call::parse(
            READ,
            r#"{"shareId":"share","path":"planung/auftrag.pdf","offset":12}"#,
        )
        .unwrap();
        assert_eq!(
            read.activity_arguments(),
            json!({"shareId":"share","path":"planung/auftrag.pdf"})
        );
        assert_eq!(count(&json!([])), json!({"count":0}));
    }
}
