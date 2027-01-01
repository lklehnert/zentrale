//! A regular input owns its tool receipts. The encrypted journal is removed
//! in the transaction that finishes the input.
use super::*;
use serde::{Serialize, de::DeserializeOwned};
use zentrale_engine::stream::Function;

pub const UNCERTAIN: &str = "The previous tool call may have run. Inspect the workspace with a different command and continue from saved results. Repeating the unconfirmed call is blocked until a new user instruction.";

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

#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum ModelStep {
    Answer(String),
    Calls(Vec<Function>),
}

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    destination: Destination,
    step: ModelStep,
}

pub(crate) struct Output {
    pub id: String,
    pub content: String,
}

fn key(agent: &str, input: &str) -> String {
    format!("turn/{agent}/{input}")
}

// Nonempty provider call IDs occupy the keys below this one.
fn step_key(agent: &str, input: &str) -> String {
    format!("{}/", key(agent, input))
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

pub(super) fn model_step(
    store: &mut Store,
    chat: &Value,
    agent: &str,
    input: &str,
    calls: &HashSet<String>,
) -> Result<Option<ModelStep>> {
    let Some(mut checkpoint) = read::<Checkpoint>(store, &step_key(agent, input))? else {
        return Ok(None);
    };
    if checkpoint.destination != Destination::from_chat(chat)? {
        return Ok(None);
    }
    if let ModelStep::Calls(pending) = &mut checkpoint.step {
        // A receipt means the tool may have run, even if its result is absent.
        pending.retain(|call| !calls.contains(&call.id));
    }
    Ok(Some(checkpoint.step))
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
                "SELECT name FROM credential_records WHERE name>? AND name<? ORDER BY rowid",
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
    Model(ModelStep, &'a Value),
    Start(Function, &'a Value),
    Finish(Output),
}

enum Mode {
    Insert,
    Update,
    Replace,
}

pub(super) struct Write {
    key: String,
    encrypted: Vec<u8>,
    mode: Mode,
}

impl Write {
    pub fn prepare(
        store: &mut Store,
        agent: &str,
        input: &str,
        change: Change<'_>,
    ) -> Result<Self> {
        let prefix = key(agent, input);
        let (key, raw, mode) = match change {
            Change::Model(step, chat) => (
                step_key(agent, input),
                serde_json::to_vec(&Checkpoint {
                    destination: Destination::from_chat(chat)?,
                    step,
                }),
                Mode::Replace,
            ),
            Change::Start(function, chat) => {
                let key = format!("{prefix}/{}", function.id);
                (
                    key,
                    serde_json::to_vec(&Receipt {
                        function,
                        destination: Destination::from_chat(chat)?,
                        result: None,
                    }),
                    Mode::Insert,
                )
            }
            Change::Finish(output) => {
                let key = format!("{prefix}/{}", output.id);
                let mut entry: Receipt = read(store, &key)?.ok_or(Error::Internal)?;
                if entry.function.id != output.id || entry.result.is_some() {
                    return Err(Error::Internal);
                }
                entry.result = Some(output.content);
                (key, serde_json::to_vec(&entry), Mode::Update)
            }
        };
        let raw = Zeroizing::new(raw.map_err(|_| Error::Internal)?);
        let sealed = store
            .seal_credential(&key, &raw)
            .map_err(|_| Error::Internal)?;
        Ok(Self {
            key,
            encrypted: sealed,
            mode,
        })
    }

    pub fn commit(self, db: &Connection) -> Result<()> {
        let statement = match self.mode {
            Mode::Insert => "INSERT INTO credential_records(name,ciphertext) VALUES (?1,?2)",
            Mode::Update => "UPDATE credential_records SET ciphertext=?2 WHERE name=?1",
            Mode::Replace => {
                "INSERT INTO credential_records(name,ciphertext) VALUES (?1,?2)
                ON CONFLICT(name) DO UPDATE SET ciphertext=excluded.ciphertext"
            }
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
    fn resumes_unstarted_tools_or_a_saved_answer_after_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("db.sqlite");
        let open = || Store::new(database::prepare(&path).unwrap(), &path, false).unwrap();
        let mut store = open();
        let chat = json!({"providerId":"native","modelId":"fixture","requireVpn":false});
        let agent = "agent";
        let input = "input";
        store.db.execute(
            "INSERT INTO work_queue(kind,id,parent_id,data) VALUES ('agent_input',?,?,json_object('status','active'))",
            params![input, agent],
        ).unwrap();
        let function = |id: &str| Function {
            id: id.into(),
            name: "run_shell".into(),
            arguments: "{}".into(),
        };
        let (done, uncertain, pending) =
            (function("done"), function("uncertain"), function("pending"));
        let model = Write::prepare(
            &mut store,
            agent,
            input,
            Change::Model(
                ModelStep::Calls(vec![done.clone(), uncertain.clone(), pending]),
                &chat,
            ),
        )
        .unwrap();
        model.commit(&store.db).unwrap();
        for started in [done, uncertain] {
            Write::prepare(&mut store, agent, input, Change::Start(started, &chat))
                .unwrap()
                .commit(&store.db)
                .unwrap();
        }
        Write::prepare(
            &mut store,
            agent,
            input,
            Change::Finish(Output {
                id: "done".into(),
                content: "confirmed result".into(),
            }),
        )
        .unwrap()
        .commit(&store.db)
        .unwrap();
        drop(store);

        let mut store = open();
        let receipts = active(&mut store, agent).unwrap();
        let mut history = vec![json!({"id":input,"role":"user","content":"Auftrag"})];
        let restored = restore(&chat, input, &mut history, receipts, false).unwrap();
        assert_eq!(restored.uncertain[0].id, "uncertain");
        assert!(
            history
                .iter()
                .any(|message| message["content"] == "confirmed result")
        );
        assert!(
            matches!(model_step(&mut store,&chat,agent,input,&restored.calls).unwrap(),
            Some(ModelStep::Calls(calls)) if calls.len()==1 && calls[0].id == "pending")
        );
        let other_model = json!({"providerId":"native","modelId":"other","requireVpn":false});
        assert!(
            model_step(&mut store, &other_model, agent, input, &restored.calls)
                .unwrap()
                .is_none()
        );

        Write::prepare(
            &mut store,
            agent,
            input,
            Change::Model(ModelStep::Answer("Fertig".into()), &chat),
        )
        .unwrap()
        .commit(&store.db)
        .unwrap();
        drop(store);
        let mut store = open();
        assert!(
            matches!(model_step(&mut store, &chat, agent, input, &HashSet::new()).unwrap(),
            Some(ModelStep::Answer(text)) if text=="Fertig")
        );
        clear_completed(&store.db, agent).unwrap();
        assert!(
            model_step(&mut store, &chat, agent, input, &HashSet::new())
                .unwrap()
                .is_none()
        );
    }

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
