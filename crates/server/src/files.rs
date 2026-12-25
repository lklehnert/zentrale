//! Only bytes assigned to this conversation can be read or exported.
use super::*;
use axum::extract::{Path, Query};
use base64ct::{Base64, Encoding};
use zentrale_engine::attachments::{self, Transfer};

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

fn mime(bytes: &[u8]) -> &'static str {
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
        let (a, permission, archived, _) = chat::header(db, text(&user, "id"), &agent, "")?;
        if permission != "owner"
            || archived
            || a["providerId"] != "native"
            || !text(&a, "projectId").is_empty()
        {
            return Err(chat::GONE.into());
        }
        let meta = store(db, &agent, &file, &name, &bytes)?;
        Ok(Json(meta).into_response())
    })
    .await
}

pub fn store(db: &Connection, agent: &str, file: &str, name: &str, bytes: &[u8]) -> Result<Value> {
    let kind = mime(bytes);
    let meta = json!({"name":name,"id":file,"size":bytes.len(),"mimeType":kind,"agentId":agent,"projectId":""});
    let inserted = db.execute(
        "INSERT INTO attachments(agent_id,project_id,id,metadata,bytes)
            VALUES(?1,'',?2,?3,?4) ON CONFLICT(agent_id,id) DO NOTHING",
        params![agent, file, meta, bytes],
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

fn load(db: &Connection, agent: &str, file: &str) -> Result<Option<(String, Vec<u8>)>> {
    Ok(db.query_row("SELECT f.metadata->>'name',f.bytes FROM attachments f JOIN active_conversations a ON a.id=f.agent_id
        WHERE f.agent_id=?1 AND f.id=?2 AND f.project_id=a.parent_id AND f.metadata->>'id'=f.id
        AND f.metadata->>'agentId'=a.id AND coalesce(f.metadata->>'projectId','')=a.parent_id",
        [agent,file],|r|Ok((r.get(0)?,r.get(1)?))).optional()?)
}

async fn download(
    State(app): State<App>,
    Path((agent, file)): Path<(String, String)>,
    Query(args): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response> {
    let save = args.get("download").is_some_and(|s| s == "1");
    blocking(move || {
        let store = app.store()?;
        let db = &store.db;
        let user = app.require(db, &headers)?;
        let (a, ..) = chat::header(db, text(&user, "id"), &agent, "")?;
        let action = attachments::request(&file, false, save, text(&a, "projectId").is_empty(), 0);
        if action == Transfer::Missing {
            return Ok(Status::NOT_FOUND.into_response());
        }
        let Some((name, bytes)) = load(db, &agent, &file)? else {
            return Ok(Status::NOT_FOUND.into_response());
        };
        let mime = mime(&bytes);
        if !save && !mime.starts_with("image/") {
            return Ok(Status::NOT_FOUND.into_response());
        }
        let mut response = (
            [
                (
                    h::CONTENT_TYPE,
                    if save {
                        "application/octet-stream"
                    } else {
                        mime
                    },
                ),
                (h::CONTENT_SECURITY_POLICY, "sandbox; default-src 'none'"),
                (h::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (h::CACHE_CONTROL, "private, no-store"),
                (
                    h::HeaderName::from_static("cross-origin-resource-policy"),
                    "same-origin",
                ),
            ],
            bytes,
        )
            .into_response();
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

pub fn part(name: &str, bytes: &[u8]) -> Value {
    let kind = mime(bytes);
    if kind == "text/plain" {
        json!({"type":"text","text":json!({"filename":name,"content":std::str::from_utf8(bytes).unwrap()}).to_string()})
    } else {
        let data = format!("data:{kind};base64,{}", Base64::encode_string(bytes));
        if kind.starts_with("image/") {
            json!({"type":"image_url","image_url":{"url":data}})
        } else {
            json!({"type":"file","file":{"filename":name,"file_data":data}})
        }
    }
}

pub fn content(db: &Connection, agent: &str, message: &Value) -> Result<Value> {
    let Some(files) = message["attachments"].as_array().filter(|v| !v.is_empty()) else {
        return Ok(message["content"].clone());
    };
    let mut parts = Vec::new();
    if let Some(content) = message["content"].as_str().filter(|s| !s.is_empty()) {
        parts.push(json!({"type":"text","text":content}))
    }
    for file in files {
        let (name, bytes) = load(db, agent, text(file, "id"))?.ok_or("Anhang nicht verfügbar.")?;
        let part = part(&name, &bytes);
        parts.push(part)
    }
    Ok(parts.into())
}

async fn export(
    State(app): State<App>,
    Path(agent): Path<String>,
    headers: HeaderMap,
) -> Result<Response> {
    blocking(move||{
        let mut store=app.store()?;
        let db=store.db.transaction()?;
        let user=app.require(&db,&headers)?;
        let caller=text(&user,"id");
        let (a,_,_,workspace)=chat::header(&db,caller,&agent,"")?;
        let group=text(&a,"projectId");
        let mut threads=chat::rows(&db,zentrale_engine::conversations::EXPORT_THREADS,[caller,group,&agent])?;
        let mut attachments=json!({});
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
                        if attachments[id].get(file).is_none(){
                            attachments[id][file]=load(&db,id,file)?.map(|(_,data)|Base64::encode_string(&data)).into();
                        }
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
        db.commit()?;
        drop(store);
        Ok(([(h::CACHE_CONTROL,"private, no-store"),(h::X_CONTENT_TYPE_OPTIONS,"nosniff")],
            Json(json!({"version":1,"exportedAt":at,"projectId":group,"projectName":workspace,"threads":threads,"attachments":attachments}))).into_response())
    }).await
}
