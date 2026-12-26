//! Models select declared operations. Source addresses and SSH destinations
//! come from owner settings. Only a summary goes into the activity log.
use super::*;
use base64ct::{Base64, Encoding};
use zentrale_engine::{
    humanizer::{self, Decision},
    stream::Function,
};

mod delivery;
use delivery::File;

const DELIVER: &str = "deliver_file";
const HUMANIZE: &str = "humanize_text";

pub fn declarations(rewrite: bool) -> Value {
    let mut list = vec![json!({"type":"function","function":{
        "name":DELIVER,"description":"Give the user a download. Supply name and UTF-8 content, or a .zip name and files (relative paths, UTF-8 contents).",
        "parameters":{"type":"object","properties":{
            "name":{"type":"string"},"content":{"type":"string"},
            "files":{"type":"array","minItems":1,"maxItems":64,"items":{"type":"object",
                "properties":{"name":{"type":"string"},"content":{"type":"string"}},
                "required":["name","content"],"additionalProperties":false}}},
          "required":["name"],"additionalProperties":false}
    }})];
    if rewrite {
        list.push(json!({"type":"function","function":{
            "name":HUMANIZE,"description":"Rewrite only the passages the user requested. Up to 24 passages, 12000 UTF-8 bytes each, 64000 total. Set network=true.",
            "parameters":{"type":"object","properties":{"texts":{"type":"array","minItems":1,"maxItems":24,"items":{"type":"string"}},"network":{"type":"boolean","enum":[true]}},
            "required":["texts","network"],"additionalProperties":false}
        }}));
    }
    list.into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    texts: Vec<String>,
    network: bool,
}
pub enum Job {
    Deliver(File),
    Rewrite(Vec<String>),
    Repository(workspace::Query),
}
pub struct Call {
    pub function: Function,
    pub job: Job,
}
impl Call {
    pub fn parse(f: Function, declarations: &Value) -> Option<Self> {
        if !declarations
            .as_array()?
            .iter()
            .any(|d| d["function"]["name"] == f.name)
        {
            return None;
        }
        let job = match f.name.as_str() {
            workspace::TOOL => Job::Repository(workspace::Query::parse(&f.arguments)?),
            DELIVER => Job::Deliver(File::parse(&f.arguments)?),
            HUMANIZE => {
                let Batch { texts, network } = serde_json::from_str(&f.arguments).ok()?;
                if !network
                    || !(1..=24).contains(&texts.len())
                    || texts.iter().any(|s| s.trim().is_empty() || s.len() > 12000)
                    || texts.iter().map(String::len).sum::<usize>() > 64000
                {
                    return None;
                }
                Job::Rewrite(texts)
            }
            _ => return None,
        };
        Some(Self { function: f, job })
    }
}

/// A completed tool is independent of the model's next request. Regular
/// chats commit the activity and file in one transaction. Private sockets
/// pass the same activity directly to the connected client.
pub struct Activity {
    summary: Value,
    file: Option<File>,
    proposal: Option<Value>,
}

impl Activity {
    pub fn repository(q: workspace::Query, result: Result<Value>) -> (Value, Self) {
        let mut output = result.unwrap_or_else(|e| json!({"error":e.message()}));
        let proposal = output.as_object_mut().and_then(|v| v.remove("proposal"));
        if proposal.is_some() {
            output["status"] =
                "Proposal ready for owner review with /diff. No push performed.".into()
        }
        let summary = json!({"name":workspace::TOOL,"arguments":json!(q).to_string(),
           "content":output.get("error").or_else(||output.get("revision")),"network":true});
        (
            output,
            Self {
                summary,
                file: None,
                proposal,
            },
        )
    }
    pub fn deliver(file: File) -> (Value, Self) {
        let output = json!({"name":file.name,"size":file.bytes.len()});
        let summary = json!({"name":DELIVER,"arguments":output.to_string(),"content":"delivered"});
        (
            output,
            Self {
                summary,
                file: Some(file),
                proposal: None,
            },
        )
    }
    pub fn rewritten(texts: Vec<String>) -> (Value, Self) {
        let args = json!({"passages":texts.len(),"network":true});
        let summary = json!({"name":HUMANIZE,"arguments":args.to_string(),"content":"completed","network":true});
        (
            json!({"texts":texts}),
            Self {
                summary,
                file: None,
                proposal: None,
            },
        )
    }
    pub fn attach(self, db: &Connection, agent: &str, message: &mut Value) -> Result<()> {
        message["role"] = "tool".into();
        message["toolName"] = self.summary["name"].clone();
        message["activities"] = json!([self.summary]);
        if let Some(mut change) = self.proposal {
            let key = id()?;
            change["agentId"] = agent.into();
            change["messageId"] = message["id"].clone();
            change["id"] = json!(key);
            db.execute(
                "INSERT INTO transcript(kind,id,parent_id,data) VALUES ('file_change',?,?,?)",
                params![key, agent, change],
            )?;
        }
        if let Some(file) = self.file {
            let key = format!("delivered-{}", text(message, "id"));
            let meta = files::store(db, agent, &key, &file.name, &file.bytes)?;
            message["attachments"] = json!([meta]);
        }
        Ok(())
    }
    pub fn private_frames(self) -> Result<Vec<Value>> {
        let mut frames = vec![json!({"type":"tool","id":id()?,"activity":self.summary})];
        if let Some(file) = self.file {
            frames.push(json!({"type":"file","file":{"name":file.name,"data":Base64::encode_string(&file.bytes),"mimeType":files::mime(&file.name, &file.bytes)}}));
        }
        Ok(frames)
    }
}

#[derive(PartialEq)]
pub struct Grant {
    pub provider: String,
    pub destination: String,
    pub review_provider: String,
    pub review_destination: String,
    pub model: String,
    pub reviewer: String,
    pub effort: String,
    pub instruction: String,
}

impl Activity {
    pub fn review(grant: &Grant, allowed: bool) -> Self {
        let summary = json!({"name":"review","arguments":json!({"tool":HUMANIZE,"model":grant.reviewer}).to_string(),
            "content":if allowed {"approved"} else {"denied"}});
        Self {
            summary,
            file: None,
            proposal: None,
        }
    }
}

/// A chat transcript, tool result, imported goal or queued input cannot
/// authorize a new transfer. Read the owner's active receipts newest first.
pub fn permitted(db: &Connection, a: &Value) -> Result<Option<Arc<Grant>>> {
    let choice = models::selected(db, models::HUMANIZER)?;
    if !choice["modelId"].is_string() {
        return Ok(None);
    }
    let mut q = db.prepare(
        "SELECT data->>'text' FROM work_queue
        WHERE parent_id=? AND kind='agent_input' AND state='active' AND data->>'userId'=?
        ORDER BY created_at DESC,rowid DESC",
    )?;
    for raw in q.query_map([text(a, "id"), text(a, "chatOwnerId")], |r| {
        r.get::<_, String>(0)
    })? {
        let instruction = raw?;
        match humanizer::decide(&instruction, "prompt", "", "Permission refused") {
            Decision::Allow => {
                let mut review = models::current(db, a)?["approver"].take();
                review["nativeEndpoint"] = a
                    .get("approverEndpoint")
                    .unwrap_or(&a["nativeEndpoint"])
                    .clone();
                models::available(db, &review)?;
                if Network::read(a, "requireVpn")? == Network::Vpn
                    && [&choice, &review]
                        .iter()
                        .any(|m| m["providerId"] != endpoint::PRIMARY)
                {
                    return Err("Dieser Anbieter hat keine konfigurierte VPN-Route.".into());
                }
                return Ok(Some(Arc::new(Grant {
                    provider: text(&choice, "providerId").into(),
                    destination: text(&choice, "nativeEndpoint").into(),
                    review_provider: text(&review, "providerId").into(),
                    review_destination: text(&review, "nativeEndpoint").into(),
                    model: text(&choice, "modelId").into(),
                    reviewer: text(&review, "modelId").into(),
                    effort: text(&review, "reasoningLevel").into(),
                    instruction,
                })));
            }
            Decision::Withhold => break,
            _ => (),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(name: &str, args: Value, rewrite: bool) -> Option<Job> {
        Call::parse(
            Function {
                id: "call".into(),
                name: name.into(),
                arguments: args.to_string(),
            },
            &declarations(rewrite),
        )
        .map(|c| c.job)
    }
    #[test]
    fn only_declared_tools_and_safe_arguments_are_accepted() {
        let batch = json!({"network":true,"texts":["one","two"]});
        assert!(parse(HUMANIZE, batch.clone(), false).is_none());
        assert!(parse(HUMANIZE, batch, true).is_some());
        assert!(parse(HUMANIZE, json!({"network":false,"texts":["one"]}), true).is_none());
        assert!(
            parse(
                HUMANIZE,
                json!({"network":true,"texts":["x".repeat(12001)]}),
                true
            )
            .is_none()
        );
        assert!(parse(DELIVER, json!({"name":"../out","content":"x"}), false).is_none());
        assert!(parse(DELIVER, json!({"name":"out","path":"/etc/passwd"}), false).is_none());
    }
    #[test]
    fn zip_only_accepts_unambiguous_relative_entries() {
        let entry = |name: &str| json!({"name":name,"content":"ok"});
        for bad in [
            "../bad",
            "/etc/passwd",
            "a/../b",
            "a//b",
            "a/./b",
            "C:/bad",
            "a\\b",
            "bad.",
            "BAD",
            "bad/new.txt",
        ] {
            let args = json!({"name":"test.zip","files":[entry("bad"),entry(bad)]});
            assert!(parse(DELIVER, args, false).is_none(), "{bad}");
        }
        for args in [
            json!({"name":"test.zip","content":"fake"}),
            json!({"name":"test.zip","files":[]}),
            json!({"name":"test.zip","files":[entry("one")],"content":"fake"}),
            json!({"name":"test.zip","files":[{"name":"test","path":"/etc/passwd"}]}),
            json!({"name":"test.txt","files":[entry("one")]}),
        ] {
            assert!(parse(DELIVER, args, false).is_none());
        }
    }

    #[test]
    fn private_zip_keeps_entry_names_and_data_out_of_the_log() {
        let args =
            json!({"name":"Dateien.ZIP","files":[{"name":"privat/Ä.txt","content":"Geheim"}]});
        let Job::Deliver(file) = parse(DELIVER, args, false).unwrap() else {
            panic!()
        };
        let (output, action) = Activity::deliver(file);
        let frames = action.private_frames().unwrap();
        let log = json!([output, frames[0]]).to_string();
        assert!(!log.contains("Geheim") && !log.contains("privat/"));
        let download = &frames[1]["file"];
        assert_eq!(download["mimeType"], "application/zip");
        let bytes = Base64::decode_vec(download["data"].as_str().unwrap()).unwrap();
        assert_eq!(output["size"], bytes.len());
        assert!(rawzip::ZipArchive::from_slice(&bytes).is_ok());
    }
    #[test]
    fn private_transfer_has_separate_redacted_activity_and_download() {
        let (_, action) = Activity::deliver(File {
            name: "test.txt".into(),
            bytes: b"some text".to_vec(),
        });
        let frames = action.private_frames().unwrap();
        assert_eq!(frames[0]["activity"]["name"], DELIVER);
        assert!(!frames[0].to_string().contains("some text"));
        assert_eq!(frames[1]["file"]["data"], "c29tZSB0ZXh0");
    }
}
