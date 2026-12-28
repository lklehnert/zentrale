//! A regular input owns its tool receipts. The encrypted journal is removed
//! in the transaction that finishes the input.
use super::*;
use serde::{Serialize, de::DeserializeOwned};
use zentrale_engine::stream::Function;

pub const UNCERTAIN: &str = "The previous tool call may have run before the connection closed. Inspect its effects before repeating it.";

#[derive(Serialize, Deserialize, PartialEq)]
struct Destination {
    provider: String,
    endpoint: String,
    model: String,
    network: Network,
}

impl Destination {
    fn from_chat(chat: &Value) -> Result<Self> {
        Ok(Self {
            provider: text(chat, "providerId").into(),
            endpoint: text(chat, "nativeEndpoint").into(),
            model: text(chat, "modelId").into(),
            network: Network::read(chat, "requireVpn")?,
        })
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Receipt {
    destination: Destination,
    function: Function,
    result: Option<String>,
}

pub(crate) struct Output {
    pub id: String,
    pub content: String,
}

fn key(agent: &str, input: &str) -> String {
    format!("turn/{agent}/{input}")
}

fn read<T: DeserializeOwned>(store: &mut Store, key: &str) -> Result<Option<T>> {
    let Some(data) = store
        .read(key)
        .map_err(|_| Error::Internal)?
        .map(Zeroizing::new)
    else {
        return Ok(None);
    };
    Ok(Some(
        serde_json::from_slice(&data).map_err(|_| Error::Internal)?,
    ))
}

pub(super) struct Saved {
    pub calls: std::collections::HashSet<String>,
    pub uncertain: Vec<Function>,
}

pub(super) fn restore(
    chat: &Value,
    anchor: &str,
    history: &mut Vec<Value>,
    mut receipts: HashMap<String, Vec<Receipt>>,
    humanizer: bool,
) -> Result<Saved> {
    let destination = Destination::from_chat(chat)?;
    let mut saved = Saved {
        calls: Default::default(),
        uncertain: Vec::new(),
    };
    let mut messages = Vec::with_capacity(history.len());
    for mut item in history.drain(..) {
        let input = item
            .as_object_mut()
            .unwrap()
            .remove("id")
            .unwrap_or(Value::Null);
        messages.push(item);
        let input = input.as_str().unwrap_or_default();
        let Some(entries) = receipts.remove(input) else {
            continue;
        };
        for entry in entries {
            saved.calls.insert(entry.function.id.clone());
            if entry.result.is_none() && input == anchor {
                saved.uncertain.push(entry.function.clone());
            }
            if entry.destination == destination
                && (entry.function.name != "humanize_text" || humanizer)
            {
                let result = entry
                    .result
                    .unwrap_or_else(|| json!({"error":UNCERTAIN}).to_string());
                messages.extend(exchange(&entry.function, result));
            } else {
                messages.push(json!({"role":"assistant","content":UNCERTAIN}));
            }
        }
    }
    *history = messages;
    Ok(saved)
}

pub(super) fn active(store: &mut Store, agent: &str) -> Result<HashMap<String, Vec<Receipt>>> {
    let inputs = chat::rows(
        &store.db,
        "SELECT json_quote(id) FROM work_queue WHERE kind='agent_input' AND parent_id=? AND state='active'",
        [agent],
    )?;
    let mut receipts = HashMap::new();
    for input in inputs {
        let input = input.as_str().ok_or(Error::Internal)?;
        let prefix = key(agent, input);
        let mut entries: Vec<Receipt> = read(store, &prefix)?.unwrap_or_default();
        let names = {
            let mut query = store.db.prepare(
                "SELECT name FROM credential_records WHERE name>=? AND name<? ORDER BY rowid",
            )?;
            query
                .query_map([format!("{prefix}/"), format!("{prefix}0")], |row| {
                    row.get::<_, String>(0)
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for name in names {
            entries.push(read(store, &name)?.ok_or(Error::Internal)?);
        }
        if !entries.is_empty() {
            receipts.insert(input.to_owned(), entries);
        }
    }
    Ok(receipts)
}

pub(super) fn latest(db: &Connection, agent: &str) -> Result<String> {
    Ok(db.query_row(
        "SELECT id FROM work_queue WHERE kind='agent_input' AND parent_id=? AND state='active'
         ORDER BY data->>'deliveredAt' DESC,rowid DESC LIMIT 1",
        [agent],
        |r| r.get(0),
    )?)
}

pub(super) enum Change<'a> {
    Start(Function, &'a Value),
    Finish(Output),
}

pub(super) struct Write {
    key: String,
    encrypted: Vec<u8>,
    create: bool,
}

impl Write {
    pub fn prepare(
        store: &mut Store,
        agent: &str,
        input: &str,
        change: Change<'_>,
    ) -> Result<Self> {
        let prefix = key(agent, input);
        let (key, entry, create) = match change {
            Change::Start(function, chat) => {
                let key = format!("{prefix}/{}", function.id);
                (
                    key,
                    Receipt {
                        function,
                        destination: Destination::from_chat(chat)?,
                        result: None,
                    },
                    true,
                )
            }
            Change::Finish(output) => {
                let key = format!("{prefix}/{}", output.id);
                let mut entry: Receipt = read(store, &key)?.ok_or(Error::Internal)?;
                if entry.function.id != output.id || entry.result.is_some() {
                    return Err(Error::Internal);
                }
                entry.result = Some(output.content);
                (key, entry, false)
            }
        };
        let raw = Zeroizing::new(serde_json::to_vec(&entry).map_err(|_| Error::Internal)?);
        let sealed = store
            .seal_credential(&key, &raw)
            .map_err(|_| Error::Internal)?;
        Ok(Self {
            key,
            encrypted: sealed,
            create,
        })
    }

    pub fn commit(self, db: &Connection) -> Result<()> {
        let statement = if self.create {
            "INSERT INTO credential_records(name,ciphertext) VALUES (?1,?2)"
        } else {
            "UPDATE credential_records SET ciphertext=?2 WHERE name=?1"
        };
        if db.execute(statement, (self.key, self.encrypted))? != 1 {
            return Err(Error::Internal);
        }
        Ok(())
    }
}

pub(super) fn clear_completed(db: &Connection, agent: &str) -> Result<()> {
    db.execute(
        "WITH inputs(name) AS (
            SELECT 'turn/'||parent_id||'/'||id FROM work_queue
            WHERE parent_id=? AND kind='agent_input' AND state='active'
         )
         DELETE FROM credential_records WHERE name IN inputs OR name IN (
            SELECT c.name FROM inputs i CROSS JOIN credential_records c
            WHERE c.name >= i.name||'/' AND c.name < i.name||'0'
         )",
        [agent],
    )?;
    Ok(())
}

pub(super) fn exchange(function: &Function, output: String) -> [Value; 2] {
    [invocations([function]), tool_result(function, output)]
}

pub(super) fn invocations<'a>(functions: impl IntoIterator<Item = &'a Function>) -> Value {
    let calls = functions
        .into_iter()
        .map(|function| {
            json!({"id":function.id,"type":"function",
            "function":{"name":function.name,"arguments":function.arguments}})
        })
        .collect::<Vec<_>>();
    json!({"role":"assistant","content":null,"tool_calls":calls})
}

pub(super) fn tool_result(function: &Function, output: String) -> Value {
    json!({"role":"tool","tool_call_id":function.id,"content":output})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_long_journals_with_legacy_receipts_and_clears_only_finished_inputs() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("db.sqlite");
        let open = || Store::new(database::prepare(&path).unwrap(), &path, false).unwrap();
        let mut store = open();
        let chat = json!({"providerId":"native","modelId":"fixture","requireVpn":false});
        let function = |i| Function {
            id: format!("call-{i}"),
            name: "share_list".into(),
            arguments: "{}".into(),
        };
        let agent = "agent";
        let input = "input";
        let legacy = Receipt {
            destination: Destination::from_chat(&chat).unwrap(),
            function: function(0),
            result: Some("legacy result".into()),
        };
        let at = timestamp(&store.db).unwrap();
        store
            .db
            .execute(
                "INSERT INTO work_queue(kind,id,parent_id,data,created_at)
             VALUES ('agent_input',?,?,json_object('status','active'),?)",
                params![input, agent, at],
            )
            .unwrap();
        let bytes = serde_json::to_vec(&vec![legacy]).unwrap();
        store
            .with_credential(&key(agent, input), Some(&bytes), |_| Ok(()))
            .unwrap();
        // A different input with the same prefix is outside the cleanup range.
        let unrelated = key(agent, "input-extra/call-1");
        store
            .with_credential(&unrelated, Some(b"other"), |_| Ok(()))
            .unwrap();
        store.db.execute_batch("BEGIN IMMEDIATE").unwrap();
        for i in 1..=1050 {
            let f = function(i);
            let output = Output {
                id: f.id.clone(),
                content: format!("result-{i}"),
            };
            Write::prepare(&mut store, agent, input, Change::Start(f, &chat))
                .unwrap()
                .commit(&store.db)
                .unwrap();
            Write::prepare(&mut store, agent, input, Change::Finish(output))
                .unwrap()
                .commit(&store.db)
                .unwrap();
        }
        store.db.execute_batch("COMMIT").unwrap();
        drop(store);
        let mut store = open();
        let mut recovered = active(&mut store, agent).unwrap();
        let receipts = recovered.remove(input).unwrap();
        assert_eq!(receipts.len(), 1051);
        assert_eq!(receipts[0].result.as_deref(), Some("legacy result"));
        for (i, receipt) in receipts.into_iter().enumerate().skip(1) {
            assert_eq!(receipt.function.id, function(i).id);
            assert_eq!(receipt.result, Some(format!("result-{i}")));
        }
        clear_completed(&store.db, agent).unwrap();
        assert!(active(&mut store, agent).unwrap().is_empty());
        assert_eq!(
            store.read(&unrelated).unwrap().as_deref(),
            Some(b"other".as_slice())
        );
    }
}
