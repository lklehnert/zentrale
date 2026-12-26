//! One set of account-scoped reads for HTTP, navigation and live updates.
use super::*;
use rusqlite::named_params;
use std::sync::LazyLock;
use zentrale_engine::{conversations as sql, storage};
pub const GONE: &str = "Unterhaltung nicht verfügbar.";
pub const ZERO: &str = "0001-01-01T00:00:00Z";
pub fn rows(db: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Value>> {
    Ok(db
        .prepare(sql)?
        .query_map(args, |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
pub fn project(v: &Value, fields: &str) -> Value {
    Value::Object(
        fields
            .split_whitespace()
            .filter_map(|k| {
                v.get(k)
                    .filter(|x| !x.is_null())
                    .map(|x| (k.to_string(), x.clone()))
            })
            .collect(),
    )
}
pub fn access(db: &Connection, user: &str, id: &str) -> Result<()> {
    db.query_row(
        "SELECT 1 FROM authorized_conversations WHERE user_id=? AND id=?",
        [user, id],
        |_| Ok(()),
    )
    .optional()?
    .ok_or(GONE.into())
}
pub fn header(
    db: &Connection,
    user: &str,
    id: &str,
    legacy: &str,
) -> Result<(Value, String, bool, String)> {
    if id.is_empty() && legacy.is_empty() {
        return Err(GONE.into());
    }
    Ok(db
        .query_row(sql::HEADER, params![user, id, legacy], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?
        .ok_or(GONE)?)
}
pub fn editable(db: &Connection, user: &str, agent: &str) -> Result<Value> {
    let (a, permission, archived, _) = header(db, user, agent, "")?;
    if permission != "owner" || archived || a["role"] != "main" || lifecycle::imported(&a) {
        return Err(GONE.into());
    }
    Ok(a)
}

static PAGE: LazyLock<String> = LazyLock::new(|| storage::transcript(include_str!("message.sql")));
pub fn messages(db: &Connection, agent: &str, before: &str, prompts: bool) -> Result<Vec<Value>> {
    Ok(db.prepare(&PAGE)?.query_map(named_params!{":agent":agent,":before":before,":prompts":prompts,":limit":100},|row|{
        let mut v:Value=row.get(1)?;
        if row.get::<_,bool>(2)?{
            let goal=project(&v,"id objective status reason evidence updatedAt");
            return Ok(json!({"id":row.get::<_,String>(0)?,"role":"goal","content":goal.to_string(),"createdAt":v["updatedAt"]}))
        }
        if let Some(obj)=v.as_object_mut(){obj.retain(|_,v|!v.is_null())}
        if let Some(files)=v.get_mut("attachments").and_then(Value::as_array_mut){
            for file in files{*file=project(file,"id name mimeType")}
        }
        for a in v.get_mut("activities").and_then(Value::as_array_mut).into_iter().flatten(){
            *a=project(a,"name arguments content justification network")
        }
        Ok(v)
    })?.collect::<rusqlite::Result<_>>()?)
}

fn snapshot(db: &Connection, user: &str, args: &Value) -> Result<Value> {
    let (a, permission, archived, workspace) =
        header(db, user, text(args, "id"), text(args, "legacy"))?;
    let id = text(&a, "id");
    let mut snapshot = json!({"permission":permission,"archived":archived,"workspaceName":workspace,
        "imported":lifecycle::imported(&a),
        "agent":project(&a,"id name status role parentId approverId error chatNamed chatPinned requireVpn network projectId taskSources"),
        "conversationModels":models::current(db,&a)?,"messages":messages(db,id,"",false)?});
    for (kind, key, fields, filter) in [
        (
            "agent_input",
            "agentInputs",
            "id text status deliveredAt attachments",
            "AND state NOT IN ('completed','cancelled')",
        ),
        (
            "question",
            "questions",
            "id title options mode status",
            "AND state='open'",
        ),
        ("job", "jobs", "id status command startedAt", ""),
        ("goal", "goal", "id objective status reason evidence", ""),
        ("agent_run", "agentRunState", "phase", ""),
    ] {
        let mut list = rows(
            db,
            &format!(
                "SELECT data FROM work_queue WHERE parent_id=? AND kind=? {filter} ORDER BY created_at DESC,id DESC LIMIT 100"
            ),
            [id, kind],
        )?;
        for entry in &mut list {
            *entry = project(entry, fields);
            if kind == "agent_input" && entry["deliveredAt"].is_null() {
                entry["deliveredAt"] = ZERO.into()
            }
            if kind == "question" && entry["options"].is_null() {
                entry["options"] = json!([])
            }
        }
        if matches!(kind, "goal" | "agent_run") {
            snapshot[key] = list.into_iter().next().unwrap_or_default()
        } else {
            list.reverse();
            snapshot[key] = list.into()
        }
    }
    Ok(snapshot)
}
pub fn admin(user: &Value) -> Result<()> {
    if user["role"] == "admin" {
        Ok(())
    } else {
        Err("Nur für Administratoren verfügbar.".into())
    }
}
pub fn read(db: &Connection, user: &Value, request: &Request) -> Result<Option<Value>> {
    let args = &request.variables;
    let caller = text(user, "id");
    let id = text(args, "id");
    let query = request.query.as_str();
    let data = match query {
        "machines" | "sshKeys" => targets::machines(db, user, args["personal"] == true)?,
        "usageSummary" => usage::summary(db, caller, id)?,
        "privateTargets" => json!({query:workspace::private_targets(db,user)?}),
        "usageReport" => {
            admin(user)?;
            usage::report(db, args, None)?
        }
        "myUsageReport" => usage::report(db, args, Some(caller))?,
        "shortChatMemory" => json!({query:accounts::memory(db,caller)?}),
        "conversationBranches" => json!({query:lifecycle::branches(db,caller,id)?}),
        "sidebar" => {
            json!({"chats":rows(db,&sql::SIDEBAR,[caller])?, "start":models::start(db,caller)?})
        }
        "conversationDirectory" => {
            json!({"conversationDirectory":rows(db,&sql::DIRECTORY,[caller])?})
        }
        "conversation" => json!({"conversation":snapshot(db,caller,args)?}),
        "recentMessages" | "prompts" => {
            access(db, caller, id)?;
            let prompts = query == "prompts";
            json!({"messages":messages(db,id,text(args,if prompts{"beforeId"}else{"before"}),prompts)?})
        }
        "commitIdentity" => json!({"commitIdentity":accounts::identity(db,caller)?}),
        "users" => {
            admin(user)?;
            json!({"users":accounts::users(db)?})
        }
        "modelPresetPolicy" => {
            if args["personal"] != true {
                admin(user)?
            }
            models::settings(db, caller, args["personal"] == true)?
        }
        "releasedModels" => json!({"choices":models::released(db)?}),
        "modelProviders" => json!({query:models::providers(db)?}),
        "models" => {
            admin(user)?;
            json!({query:models::catalog(db,args)?})
        }
        "modelOptions" | "conversationModels" => {
            let agent = if query == "conversationModels" {
                id
            } else {
                text(args, "agentId")
            };
            let (a, ..) = header(db, caller, agent, "")?;
            models::options(db, &a)?
        }
        "grants" => {
            admin(user)?;
            json!({"targets":targets::choices(db,user,true)?,"grants":targets::grants(db,id)?})
        }
        "agentRemovalBusy" | "placement" | "repositories" => {
            access(db, caller, id)?;
            match query {
                "agentRemovalBusy" => json!({query:lifecycle::busy(db,id)?}),
                "placement" => {
                    let a = editable(db, caller, id)?;
                    json!({"agent":project(&a,"preferredTarget remoteGoose requireVpn network"),"targets":targets::choices(db,user,false)?})
                }
                _ => json!({"agent":project(&editable(db,caller,id)?,"repositories")}),
            }
        }
        "jobs" => {
            access(db, caller, id)?;
            let items = rows(
                db,
                "SELECT data FROM work_queue WHERE parent_id=? AND kind='job' ORDER BY created_at DESC,id DESC LIMIT 100",
                [id],
            )?;
            json!({query:items.iter().map(|j|project(j,"id command status error startedAt")).collect::<Vec<_>>()})
        }
        "job" => {
            let (agent, value): (String, Value) = db
                .query_row(
                    "SELECT parent_id,data FROM work_queue WHERE kind='job' AND id=?",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or(GONE)?;
            access(db, caller, &agent)?;
            json!({query:project(&value,"id status command output error")})
        }
        "conversationShares" => {
            json!({query:rows(db,sql::RECIPIENTS,[id,caller])?})
        }
        "humanizerSettings" | "privateChatSettings" => {
            admin(user)?;
            models::service_options(
                db,
                if query == "privateChatSettings" {
                    models::PRIVATE
                } else {
                    models::HUMANIZER
                },
            )?
        }
        "shortChatSystemPrompt" => {
            admin(user)?;
            json!({query:db.query_row("SELECT value FROM settings WHERE name='short_chat_system_prompt'",[],|r|r.get::<_,String>(0)).optional()?.unwrap_or_default()})
        }
        "shortChatSettings" => {
            admin(user)?;
            let settings:Value=db.query_row("SELECT json_object('retentionDays',retention_days,'vmLifetimeDays',lifetime_days,'vmTarget',target) FROM conversation_settings",[],|r|r.get(0))?;
            json!({query:settings,"targets":targets::choices(db,user,true)?})
        }
        _ => return Ok(None),
    };
    Ok(Some(data))
}

pub fn write(
    store: &mut Store,
    user: &Value,
    request: Request,
    runner: &turns::Runner,
    issuer: &str,
) -> Result<(Value, Option<(String, bool)>)> {
    let Request {
        query,
        variables: args,
    } = request;
    let caller = text(user, "id");
    let db = &store.db;
    let get = |key| text(&args, key);
    let mut wake = None;
    let data = match query.as_str() {
        "generateSSHKey" | "trustHostKey" | "deleteSSHKey" | "renameSSHKey" => {
            identity::manage(store, user, &query, &args)?
        }
        "saveMachine" | "savePool" | "deleteResource" => {
            targets::configure(db, user, &query, &args)?
        }
        "conversationKeys" => identity::keys(store, caller, get("id"), args["compatible"] == true)?,
        "setHumanizer" | "savePrivateChatSettings" => {
            admin(user)?;
            models::configure(
                db,
                if query == "savePrivateChatSettings" {
                    models::PRIVATE
                } else {
                    models::HUMANIZER
                },
                &args["choice"],
                runner,
            )?
        }
        "saveModelMetadata" => {
            admin(user)?;
            models::metadata(db, &args)?
        }
        "setModelPresetPolicy" => {
            admin(user)?;
            models::save(db, &args, None)?
        }
        "setPersonalModelDefaults" => models::save(db, &args, Some(caller))?,
        "updateShortChatMemory" => accounts::edit_memory(db, caller, &args)?,
        "deleteConversation" => {
            let agent = get("id");
            let tx = db.unchecked_transaction()?;
            lifecycle::remove(&tx, caller, agent, args["stop"] == true)?;
            tx.commit()?;
            wake = Some((agent.to_owned(), true));
            json!(true)
        }
        "branchConversation" => {
            let key = lifecycle::branch(db, user, &args, runner)?;
            if args["text"].is_string() {
                wake = Some((key.clone(), false))
            }
            json!({"id":key})
        }
        "saveUser" => {
            admin(user)?;
            accounts::save(db, caller, &args, issuer)?
        }
        "setCommitIdentity" => {
            accounts::set_identity(db, caller, &args["input"])?;
            json!(true)
        }
        "saveShortChatSystemPrompt" => {
            admin(user)?;
            let prompt = args["prompt"]
                .as_str()
                .filter(|s| s.len() <= 16_384)
                .ok_or("Ungültige Anweisung")?;
            db.execute("INSERT INTO settings(name,value) VALUES('short_chat_system_prompt',?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",[prompt])?;
            json!(true)
        }
        "setTargetGrants" => {
            admin(user)?;
            targets::set_grants(db, user, &args)?;
            json!(true)
        }
        "saveShortChatSettings" => {
            admin(user)?;
            let s = &args["input"];
            let days = |key: &str| {
                s[key]
                    .as_i64()
                    .filter(|d| (1..=3650).contains(d))
                    .ok_or("Ungültige Aufbewahrungsfrist")
            };
            if !matches!(text(s, "vmTarget"), "disabled" | "local") {
                targets::validate(db, user, text(s, "vmTarget"), true)?;
            }
            db.execute(
                "UPDATE conversation_defaults SET retention=?,lifetime=?,target=? WHERE id=1",
                params![
                    days("retentionDays")?,
                    days("vmLifetimeDays")?,
                    text(s, "vmTarget")
                ],
            )?;
            s.clone()
        }
        "createConversation" => json!({"id":lifecycle::create(db, caller, &args, runner)?}),
        "setConversationShare" => {
            let recipient: String = db
                .query_row(
                    "SELECT id FROM users WHERE username=? AND disabled=0",
                    [get("username")],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(GONE)?;
            db.execute(
                sql::SHARE,
                params![
                    get("id"),
                    caller,
                    recipient,
                    get("permission"),
                    args["related"] == true
                ],
            )?;
            json!(true)
        }
        "submitInput" => {
            let agent = get("agentId");
            let a = editable(db, caller, agent)?;
            let input = json!({"agentId":agent,"id":get("id"),"projectId":text(&a,"projectId"),"text":get("text"),"mode":get("mode"),"attachmentIds":args["attachmentIds"],
                "deliveredAt":ZERO,"userId":caller});
            let ready = runner.allowed(db, user, &a);
            let tx = store
                .db
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let fresh =
                storage::inbox::enqueue(&tx, caller, input, &timestamp(&tx)?, ready.is_ok())
                    .map_err(|why| match why.to_string().as_str() {
                        "conversation unavailable" => ready.err().unwrap_or(Error::Invalid(GONE)),
                        "receipt ID already belongs to another input" => {
                            Error::Invalid("Diese Nachricht hat bereits einen anderen Inhalt.")
                        }
                        "message queue is full (100 pending messages)" => {
                            Error::Invalid("Die Warteschlange ist voll.")
                        }
                        _ => Error::Invalid("Ungültige Nachricht oder Anhänge."),
                    })?;
            tx.commit()?;
            if fresh {
                wake = Some((agent.into(), get("mode") == "steer"));
            }
            json!({"id":get("id"),"agentId":agent})
        }
        "cancelInput" | "stopAgent" | "resumeInputs" => {
            let agent = get("agentId");
            let a = editable(db, caller, agent)?;
            let resume = query == "resumeInputs";
            if resume {
                runner.allowed(db, user, &a)?
            }
            turns::control(db, agent, &query, get("id"))?;
            if query != "cancelInput" {
                wake = Some((agent.into(), true))
            }
            json!(true)
        }
        "renameAgent"
        | "setConversationVPN"
        | "setConversationPinned"
        | "setConversationModel"
        | "setConversationRepository"
        | "setConversationTarget" => {
            let agent = if args["agentId"].is_string() {
                get("agentId")
            } else {
                get("id")
            };
            let mut a = editable(db, caller, agent)?;
            match query.as_str() {
                "setConversationTarget" | "setConversationRepository" => {
                    if lifecycle::busy(db, agent)? {
                        return Err("Die Unterhaltung läuft noch.".into());
                    }
                    if query == "setConversationTarget" {
                        targets::select(
                            db,
                            user,
                            &mut a,
                            args["target"].as_str().ok_or("Unbekanntes Ziel")?,
                        )?;
                        let remote = !get("target").is_empty();
                        if remote
                            && Network::read(&a, "requireVpn")? == Network::Vpn
                            && runner.routes.vpn.is_none()
                        {
                            return Err(workspace::VPN_REMOTE.into());
                        }
                        a["remoteGoose"] = remote.into();
                        if remote
                            && !workspace::Grant::resolve(db, &a)?
                                .is_some_and(|grant| grant.guest())
                        {
                            return Err(
                                "Diese Maschine kann keine MicroVM für den Chat ausführen.".into(),
                            );
                        }
                    } else {
                        if args["remove"] != true {
                            workspace::validate_url(get("url").trim())?;
                        }
                        let list = zentrale_engine::access::repositories(&a["repositories"].to_string(),
                              get("url").trim(),args["remove"]==true,args["writable"]==true)
                              .ok_or("Eine gültige SSH- oder öffentliche HTTPS-Adresse angeben. Push erfordert SSH.")?;
                        a["repositories"] =
                            serde_json::from_str(&list).map_err(|_| Error::Internal)?;
                        if args["remove"] != true
                            && a["repositories"].as_array().is_some_and(|r| r.len() > 16)
                        {
                            return Err("Maximal 16 Git-Quellen pro Chat.".into());
                        }
                    }
                }
                "renameAgent" => {
                    a["name"] = config::display_name(get("name"))
                        .ok_or("Ungültiger Name")?
                        .into();
                    a["chatNamed"] = true.into()
                }
                "setConversationVPN" => {
                    if lifecycle::busy(db, agent)? {
                        return Err("Die Unterhaltung läuft noch.".into());
                    }
                    if !args["network"].is_string() && !args["required"].is_boolean() {
                        return Err("Ungültige Verbindung".into());
                    }
                    let network = Network::read(&args, "required")?;
                    if network == Network::Vpn
                        && a["remoteGoose"] == true
                        && runner.routes.vpn.is_none()
                    {
                        return Err(workspace::VPN_REMOTE.into());
                    }
                    network.apply(&mut a);
                    if a["remoteGoose"] == true {
                        workspace::Grant::resolve(db, &a)?;
                    }
                }
                "setConversationPinned" => {
                    let pin = args["pinned"].as_bool().ok_or("Ungültige Einstellung")?;
                    a["chatPinned"] = pin.into();
                    if !pin {
                        a["chatUnpinnedAt"] = iso(&timestamp(db)?).into()
                    }
                }
                _ => {
                    if lifecycle::busy(db, agent)? {
                        return Err("Die Unterhaltung läuft noch.".into());
                    }
                    let review = get("role") == "approver";
                    let old = a["nativeEndpoint"].clone();
                    let previous = a["providerId"].clone();
                    models::assign(db, &mut a, &args["choice"], review)?;
                    if !review && (old!=a["nativeEndpoint"] || previous!=a["providerId"]) &&
                        args["confirmDestination"]!=a["nativeEndpoint"] && db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM transcript WHERE parent_id=?1 UNION ALL SELECT 1 FROM work_queue WHERE parent_id=?1)",
                        [agent],|r|r.get::<_,bool>(0))? {
                        return Err("Bitte die Übertragung des Verlaufs an den neuen Modellserver bestätigen.".into())
                    }
                }
            }
            db.execute(
                "UPDATE conversations SET data=CASE WHEN json_type(data,'$.summary') IS NULL
                THEN ?1 ELSE json_set(?1,'$.summary',data->'summary') END
                WHERE kind='agent' AND id=?2 AND owner_id=?3",
                params![a, agent, caller],
            )?;
            json!(true)
        }
        _ => return Err("Diese Funktion ist im Rust-Server noch nicht verfügbar.".into()),
    };
    Ok((json!({query:data}), wake))
}
