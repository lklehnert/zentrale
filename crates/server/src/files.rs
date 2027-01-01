//! Only bytes assigned to this conversation can be read or exported.
use super::*;
use axum::extract::{Path, Query};
use base64ct::{Base64, Encoding};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
};
use zentrale_engine::attachments::{self, Transfer};

mod blob;
mod input;
pub use blob::Staged;
pub use input::{Entry, Input, Inputs};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/transcript-export/{agent}", get(export))
        .route(
            "/attachments/{agent}/{file}",
            get(download)
                .post(upload)
                .layer(DefaultBodyLimit::max(attachments::MAX_FILE as usize)),
        )
}

pub fn mime(name: &str, bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(&[255, 216, 255]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF89a") || bytes.starts_with(b"GIF87a") {
        "image/gif"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else if bytes.starts_with(b"%PDF-") {
        "application/pdf"
    } else if name.to_ascii_lowercase().ends_with(".zip") && bytes.starts_with(b"PK\x03\x04") {
        "application/zip"
    } else if !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok() {
        "text/plain"
    } else {
        "application/octet-stream"
    }
}

async fn upload(
    State(app): State<App>,
    Path((agent, file)): Path<(String, String)>,
    Query(args): Query<HashMap<String, String>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Result<Response> {
    if !app.same_origin(&headers) {
        return Ok(Status::FORBIDDEN.into_response());
    }
    let name = args
        .get("name")
        .filter(|n| attachments::filename(n).is_some())
        .ok_or("Ungültiger Dateiname")?
        .clone();
    if attachments::request(&file, true, false, true, bytes.len() as i64) != Transfer::Upload {
        return Err("Ungültiger Anhang".into());
    }
    blocking(move || {
        let guard = app.store()?;
        let db = &guard.db;
        let user = app.require(db, &headers)?;
        let chat = chat::input_chat(db, text(&user, "id"), &agent)?;
        let meta = store_at(
            db,
            text(&chat, "id"),
            text(&chat, "projectId"),
            &file,
            &name,
            &bytes,
        )?;
        Ok(Json(meta).into_response())
    })
    .await
}

pub fn store(db: &Connection, agent: &str, file: &str, name: &str, bytes: &[u8]) -> Result<Value> {
    store_at(db, agent, "", file, name, bytes)
}

fn store_at(
    db: &Connection,
    agent: &str,
    project: &str,
    file: &str,
    name: &str,
    bytes: &[u8],
) -> Result<Value> {
    let kind = mime(name, bytes);
    let mut meta = metadata(agent, file, name, kind, bytes.len());
    meta["projectId"] = project.into();
    let inserted = db.execute(
        "INSERT INTO attachments(agent_id,project_id,id,metadata,bytes)
            VALUES(?1,?2,?3,?4,?5) ON CONFLICT(agent_id,id) DO NOTHING",
        params![agent, project, file, meta, bytes],
    )?;
    if inserted == 0
        && !db.query_row(
            "SELECT metadata=? AND bytes=? FROM attachments WHERE agent_id=? AND id=?",
            params![meta, bytes, agent, file],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err("Diese Dateikennung ist bereits vergeben.".into());
    }
    Ok(meta)
}

fn metadata(agent: &str, file: &str, name: &str, kind: &str, size: usize) -> Value {
    json!({"name":name,"id":file,"size":size,"mimeType":kind,"agentId":agent,"projectId":""})
}

fn load(
    db: &Connection,
    agent: &str,
    file: &str,
    limit: usize,
) -> Result<Option<(String, Vec<u8>)>> {
    Ok(db.query_row("SELECT f.metadata->>'name',f.bytes FROM attachments f JOIN active_conversations a ON a.id=f.agent_id
        WHERE f.agent_id=?1 AND f.id=?2 AND f.project_id=a.parent_id AND f.metadata->>'id'=f.id
        AND f.metadata->>'agentId'=a.id AND coalesce(f.metadata->>'projectId','')=a.parent_id AND length(f.bytes)<=?3",
        params![agent,file,limit as i64],|r|Ok((r.get(0)?,r.get(1)?))).optional()?)
}

async fn download(
    State(app): State<App>,
    Path((agent, file)): Path<(String, String)>,
    Query(args): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response> {
    let save = args.get("download").is_some_and(|s| s == "1");
    blocking(move || {
        let db = app.read_snapshot()?;
        let user = app.require(&db, &headers)?;
        let (a, ..) = chat::header(&db, text(&user, "id"), &agent, "")?;
        let action = attachments::request(&file, false, save, text(&a, "projectId").is_empty(), 0);
        if action == Transfer::Missing {
            return Ok(Status::NOT_FOUND.into_response());
        }
        let Some(entry) = blob::locate(&db, &agent, &file)? else {
            return Ok(Status::NOT_FOUND.into_response());
        };
        let mime = if save {
            "application/octet-stream"
        } else {
            let mime = blob::image_type(&db, &entry)?;
            if !mime.starts_with("image/") {
                return Ok(Status::NOT_FOUND.into_response());
            }
            mime
        };
        let size = entry.size;
        let name = entry.name.clone();
        let mut response = (
            [
                (h::CONTENT_TYPE, mime),
                (h::CONTENT_SECURITY_POLICY, "sandbox; default-src 'none'"),
                (h::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (h::CACHE_CONTROL, "private, no-store"),
                (
                    h::HeaderName::from_static("cross-origin-resource-policy"),
                    "same-origin",
                ),
            ],
            blob::stream(move |out| blob::copy(&db, &entry, out)),
        )
            .into_response();
        response
            .headers_mut()
            .insert(h::CONTENT_LENGTH, size.into());
        if save {
            let filename = attachments::filename(&name).unwrap_or_else(|| "download".into());
            let mut disposition = format!("attachment; filename=\"{filename}\"; filename*=UTF-8''");
            use std::fmt::Write;
            for b in name.as_bytes() {
                write!(&mut disposition, "%{b:02X}").unwrap()
            }
            response.headers_mut().insert(
                h::CONTENT_DISPOSITION,
                disposition.parse().map_err(|_| Error::Internal)?,
            );
        }
        Ok(response)
    })
    .await
}

fn image_part(kind: &str, bytes: &[u8]) -> Value {
    let data = format!("data:{kind};base64,{}", Base64::encode_string(bytes));
    json!({"type":"image_url","image_url":{"url":data}})
}

fn text_parts(message: &Value) -> Vec<Value> {
    match message["content"].as_str().filter(|s| !s.is_empty()) {
        Some(content) => vec![json!({"type":"text","text":content})],
        None => Vec::new(),
    }
}

pub fn hydrate(
    db: &Connection,
    agent: &str,
    history: &mut [Value],
    endpoint: &endpoint::Endpoint,
    has_vm: bool,
) -> Result<Inputs> {
    let pdf_bytes = history
        .iter()
        .filter(|message| message["active"] == 1)
        .flat_map(|message| message["attachments"].as_array().into_iter().flatten())
        .filter(|file| file["mimeType"] == "application/pdf")
        .filter_map(|file| file["size"].as_u64())
        .sum::<u64>();
    let mut inputs = Inputs::for_turn(pdf_bytes as usize, endpoint, has_vm)?;
    for message in history.iter_mut().filter(|message| message["active"] == 1) {
        message["content"] = active_content(db, agent, message, &mut inputs)?;
    }
    let mut images = RecentImages {
        bytes: (attachments::MAX_TOTAL as usize - inputs.bytes())
            .min(attachments::MAX_FILE as usize),
        count: attachments::MAX_FILES - inputs.iter().len(),
    };
    // History arrives newest first. Give prior user images the remaining
    // room after the active inputs. Only active files go to a VM.
    for message in history {
        if message["active"] != 1 && message["role"] == "user" {
            images.hydrate(db, agent, message)?;
        }
        if let Some(message) = message.as_object_mut() {
            message.remove("active");
            message.remove("attachments");
        }
    }
    Ok(inputs)
}

fn active_content(
    db: &Connection,
    agent: &str,
    message: &Value,
    inputs: &mut Inputs,
) -> Result<Value> {
    let Some(files) = message["attachments"].as_array().filter(|v| !v.is_empty()) else {
        return Ok(message["content"].clone());
    };
    let mut parts = text_parts(message);
    for file in files {
        if let Some((name, bytes)) =
            load(db, agent, text(file, "id"), attachments::MAX_FILE as usize)?
        {
            inputs.append(&mut parts, Input::new(name, bytes));
        } else {
            let unavailable = json!({"filename":file["name"],"error":"Attachment unavailable."});
            parts.push(json!({"type":"text","text":unavailable.to_string()}));
        }
    }
    Ok(parts.into())
}

struct RecentImages {
    bytes: usize,
    count: usize,
}

impl RecentImages {
    fn hydrate(&mut self, db: &Connection, agent: &str, message: &mut Value) -> Result<()> {
        let Some(files) = message["attachments"]
            .as_array()
            .filter(|files| !files.is_empty())
        else {
            return Ok(());
        };
        let mut parts = text_parts(message);
        let start = parts.len();
        for file in files {
            if self.count == 0 || self.bytes == 0 {
                break;
            }
            if !text(file, "mimeType").starts_with("image/") {
                continue;
            }
            let Some((name, bytes)) = load(db, agent, text(file, "id"), self.bytes)? else {
                continue;
            };
            let kind = mime(&name, &bytes);
            if kind.starts_with("image/") {
                let description = json!({"filename":name});
                parts.push(json!({"type":"text","text":description.to_string()}));
                parts.push(image_part(kind, &bytes));
                self.bytes -= bytes.len();
                self.count -= 1;
            }
        }
        if parts.len() > start {
            message["content"] = parts.into();
        }
        Ok(())
    }
}

async fn export(
    State(app): State<App>,
    Path(agent): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    blocking(move||{
        let db=app.read_snapshot()?;
        let user=app.require(&db,&headers)?;
        let caller=text(&user,"id");
        let (a,_,_,workspace)=chat::header(&db,caller,&agent,"")?;
        let group=text(&a,"projectId");
        let mut threads=chat::rows(&db,zentrale_engine::conversations::EXPORT_THREADS,[caller,group,&agent])?;
        let mut attachments=BTreeMap::<String,BTreeSet<String>>::new();
        for thread in &mut threads{
            let id=text(thread,"id");
            let mut cursor=String::new();
            let mut messages=Vec::new();
            loop{
                let page=chat::messages(&db,id,&cursor,false)?;
                let more=page.len()==100;
                for message in page{
                    let key=text(&message,"id");
                    if key.is_empty()||key==cursor{return Err(Error::Internal)}
                    cursor=key.to_owned();
                    for file in message["attachments"].as_array().into_iter().flatten(){
                        let file=text(file,"id");
                        attachments.entry(id.to_owned()).or_default().insert(file.to_owned());
                    }
                    messages.push(message);
                }
                if !more{break}
            }
            messages.reverse();
            let goal=db.query_row("SELECT data FROM work_queue WHERE kind='goal' AND parent_id=?",[id],|r|r.get::<_,Value>(0)).optional()?;
            thread["messages"]=messages.into();
            thread["goal"]=goal.as_ref().map(|g|chat::project(g,"id objective status evidence reason")).into();
        }
        let at=timestamp(&db)?;
        let summary=json!({"version":1,"exportedAt":at,"projectId":group,"projectName":workspace,"threads":threads}).to_string();
        let body=blob::stream(move|out|write_archive(&db,out,&summary,attachments));
        Ok(([(h::CACHE_CONTROL,"private, no-store"),(h::X_CONTENT_TYPE_OPTIONS,"nosniff"),
            (h::CONTENT_TYPE,"application/json")],body).into_response())
    }).await
}

fn write_archive(
    db: &Connection,
    out: &mut dyn Write,
    summary: &str,
    attachments: BTreeMap<String, BTreeSet<String>>,
) -> io::Result<()> {
    out.write_all(
        summary
            .strip_suffix('}')
            .ok_or(io::ErrorKind::InvalidData)?
            .as_bytes(),
    )?;
    out.write_all(b",\"attachments\":{")?;
    for (index, (agent, ids)) in attachments.into_iter().enumerate() {
        if index != 0 {
            out.write_all(b",")?;
        }
        serde_json::to_writer(&mut *out, &agent)?;
        out.write_all(b":{")?;
        for (index, id) in ids.into_iter().enumerate() {
            if index != 0 {
                out.write_all(b",")?;
            }
            serde_json::to_writer(&mut *out, &id)?;
            out.write_all(b":")?;
            match blob::locate(db, &agent, &id).map_err(|_| io::ErrorKind::InvalidData)? {
                Some(entry) => {
                    out.write_all(b"\"")?;
                    blob::base64(db, &entry, out)?;
                    out.write_all(b"\"")?;
                }
                None => out.write_all(b"null")?,
            }
        }
        out.write_all(b"}")?;
    }
    out.write_all(b"}}")
}
