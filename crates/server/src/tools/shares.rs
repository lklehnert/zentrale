//! Provider-neutral file share tools. The server selects the connector and
//! resolves the chat owner's identity for each operation.
use super::{Activity, Attachment};
use crate::{App, Error, Network, Result, config, domainshare};
use domainshare::client::{EXCERPT, TEXT_FILE_LIMIT};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

const LIST: &str = "share_list";
const DIRECTORY: &str = "share_directory";
const SEARCH: &str = "share_search";
const READ: &str = "share_read";
const DOWNLOAD: &str = "share_download";
const DENIED: &str = "Diese Dateifreigabe ist nicht verfügbar.";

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
            "Search a specific internal share. DomainShare combines search terms with AND. Query alternatives separately.",
            json!({"shareId":share,"query":string("Search terms"),"cursor":string("Optional nextCursor for the same query")}),
            json!(["shareId", "query"]),
        ),
        (
            READ,
            "Read UTF-8 text or extract the text layer of an original PDF. Prefer textPath returned by search to include indexed OCR. Read all needed excerpts using nextOffset and use the returned path for the next excerpt if present. An indexState of ocr or ocr-failed means scanned text may be missing.",
            json!({"shareId":share,"path":path,"offset":{"type":"integer","minimum":0,"maximum":TEXT_FILE_LIMIT},
                "limit":{"type":"integer","minimum":1,"maximum":EXCERPT}}),
            json!(["shareId", "path"]),
        ),
        (
            DOWNLOAD,
            "Attach the original share file to this conversation for the user to download. Use the original path.",
            json!({"shareId":share,"path":path}),
            json!(["shareId", "path"]),
        ),
    ] {
        list.push(json!({"type":"function","function":{
            "name":name,"description":description,
            "parameters":{"type":"object","properties":properties,"required":required,"additionalProperties":false}
        }}));
    }
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Arguments {
    share_id: String,
    path: String,
    query: String,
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
            SEARCH => &["shareId", "query", "cursor"],
            READ => &["shareId", "path", "offset", "limit"],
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
        let args: Arguments = serde_json::from_value(v).ok()?;
        if (kind != LIST && !config::valid_id(&args.share_id))
            || args.path.len() > 4096
            || args.cursor.len() > if kind == DIRECTORY { 1024 } else { 8192 }
            || (kind == SEARCH
                && (args.query.trim().is_empty()
                    || args.query.len() > 1024
                    || args.query.chars().any(char::is_control)))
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
                let content = match self.kind {
                    LIST => count(&output["shares"]),
                    DIRECTORY => count(&output["entries"]),
                    SEARCH => count(&output["items"]),
                    DOWNLOAD => json!("delivered"),
                    _ => json!("completed"),
                };
                let summary = json!({"name":self.kind,"arguments":arguments.to_string(),
                    "content":content,"success":true,"network":self.kind!=LIST});
                (output, Activity { summary, file })
            }
            Err(error) => Activity::failed(self.kind, arguments, error.message()),
        }
    }

    fn activity_arguments(&self) -> Value {
        let args = &self.args;
        match self.kind {
            SEARCH => json!({"shareId":args.share_id,"query":args.query.trim()}),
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
            domainshare::connection(&mut store, agent, &args.share_id)?
        };
        let routes = &app.turns.routes;
        let result = match self.kind {
            DIRECTORY => (
                client
                    .list(routes, network, &args.path, &args.cursor)
                    .await?,
                None,
            ),
            SEARCH => (
                client
                    .search(routes, network, args.query.trim(), &args.cursor)
                    .await?,
                None,
            ),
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

fn count(items: &Value) -> Value {
    items
        .as_array()
        .map_or_else(|| json!("completed"), |items| json!({"count":items.len()}))
}

#[cfg(test)]
mod tests {
    use super::*;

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
