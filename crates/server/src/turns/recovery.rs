//! A regular input owns its tool receipts. The encrypted journal is removed
//! in the transaction that finishes the input.
use super::*;
use serde::Serialize;
use zentrale_engine::stream::Function;
use zentrale_worker::goose::TOOL_LIMIT;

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

fn read(store: &mut Store, key: &str) -> Result<Vec<Receipt>> {
    let Some(data) = store
        .read(key)
        .map_err(|_| Error::Internal)?
        .map(Zeroizing::new)
    else {
        return Ok(Vec::new());
    };
    serde_json::from_slice(&data).map_err(|_| Error::Internal)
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
        let entries = read(store, &key(agent, input))?;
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

pub(super) struct Write(String, Vec<u8>);

impl Write {
    pub fn prepare(
        store: &mut Store,
        agent: &str,
        input: &str,
        change: Change<'_>,
    ) -> Result<Self> {
        let key = key(agent, input);
        let mut entries = read(store, &key)?;
        match change {
            Change::Start(function, chat) => {
                if entries.len() >= TOOL_LIMIT
                    || entries.iter().any(|e| e.function.id == function.id)
                {
                    return Err(Error::Internal);
                }
                entries.push(Receipt {
                    function,
                    destination: Destination::from_chat(chat)?,
                    result: None,
                });
            }
            Change::Finish(output) => {
                let entry = entries.last_mut().ok_or(Error::Internal)?;
                if entry.function.id != output.id || entry.result.is_some() {
                    return Err(Error::Internal);
                }
                entry.result = Some(output.content);
            }
        }
        let raw = Zeroizing::new(serde_json::to_vec(&entries).map_err(|_| Error::Internal)?);
        let sealed = store
            .seal_credential(&key, &raw)
            .map_err(|_| Error::Internal)?;
        Ok(Self(key, sealed))
    }

    pub fn commit(self, db: &Connection) -> Result<()> {
        db.execute(
            "INSERT INTO credential_records VALUES (?,?) ON CONFLICT(name) DO UPDATE SET ciphertext=excluded.ciphertext",
            (self.0, self.1),
        )?;
        Ok(())
    }
}

pub(super) fn clear_completed(db: &Connection, agent: &str) -> Result<()> {
    db.execute(
        "DELETE FROM credential_records WHERE name IN (
         SELECT 'turn/'||parent_id||'/'||id FROM work_queue
         WHERE parent_id=? AND kind='agent_input' AND state='active')",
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
