//! The installed endpoints define what can be selected. Administrators
//! release a subset, independently of users' preferred reasoning levels.
use super::*;
use chat::rows;
use zentrale_engine::storage::catalog as sql;
use zentrale_engine::{
    effort,
    models::{publish, same},
};

const UNAVAILABLE: &str = "Dieses Modell ist nicht freigegeben oder nicht mehr verfügbar.";
fn levels(model: &str) -> Vec<&'static str> {
    effort::inferred("openai", model)
        .split_whitespace()
        .collect()
}
pub fn install(
    tx: &Connection,
    runner: &endpoint::Endpoint,
    private_model: &str,
) -> database::Result<()> {
    let provider_id = &runner.provider;
    let installed=tx.query_row(
        "SELECT coalesce(data->>'nativeEndpoint','') FROM model_catalog WHERE kind='provider' AND id=?",
        [provider_id],|r|r.get::<_,String>(0)).optional()?;
    if installed.as_deref() == Some("") {
        if runner.model.is_empty() {
            return Ok(());
        }
        return Err("an imported provider already uses the reserved ID".into());
    }
    if let Some(old) = installed {
        if old != runner.destination() || runner.url.is_empty() {
            // The delete trigger also clears estimates for the previous address.
            tx.execute(
                "DELETE FROM model_catalog WHERE kind='provider' AND id=?",
                [provider_id],
            )?;
        }
    } else if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM discovered_models WHERE provider_id=?)",
        [provider_id],
        |r| r.get::<_, bool>(0),
    )? {
        return Err("unbound imported models use the reserved provider ID".into());
    }
    if !runner.url.is_empty() {
        let provider = json!({"id":provider_id,"name":runner.provider_name(),"kind":runner.kind(),"authMode":"api",
            "defaultModel":runner.model,"nativeEndpoint":runner.destination()});
        tx.execute(
            "INSERT INTO model_catalog(kind,id,data) VALUES('provider',?,?)
             ON CONFLICT(kind,id) DO UPDATE SET data=json_patch(json_remove(model_catalog.data,'$.inactive'),excluded.data)",
            params![provider_id, provider],
        )?;
        publish_catalog(tx, runner, None)?;
        if !private_model.is_empty() {
            let initial = json!({"providerId":provider_id,"modelId":private_model,"nativeEndpoint":runner.destination()});
            tx.execute(
                "INSERT INTO settings(name,value) VALUES(?,?) ON CONFLICT(name) DO NOTHING",
                params![PRIVATE, initial],
            )?;
        }
    }
    Ok(())
}

/// Manually configured models stay available even when a provider omits
/// them from discovery. Only a successful refresh replaces the remote list.
fn publish_catalog(
    db: &Connection,
    e: &endpoint::Endpoint,
    discovered: Option<&Value>,
) -> database::Result<()> {
    db.execute("DELETE FROM discovered_models WHERE provider_id=? AND (? OR coalesce(data->>'discovered',0)=0)",params![e.provider,discovered.is_some()])?;
    if let Some(page) = discovered {
        db.execute(sql::PUBLISH, params![e.provider, page])?;
    }
    let models: Vec<_> = std::iter::once(&e.model)
        .chain(&e.models)
        .map(|id| json!({"id":id,"providerId":e.provider,"name":id,"reasoningLevels":levels(id)}))
        .collect();
    db.execute(
        "INSERT OR IGNORE INTO discovered_models(provider_id,model_id,data)
        SELECT ?1,value->>'id',value FROM json_each(?2)",
        params![e.provider, json!(models)],
    )?;
    db.execute(sql::READY, [&e.provider])?;
    Ok(())
}

mod discovery;
pub use discovery::{metadata, refresh};

pub fn providers(db: &Connection) -> Result<Vec<Value>> {
    rows(db,"SELECT json_object('id',id,'kind',data->>'kind','name',data->>'name','personal',json('false'))
        FROM model_catalog WHERE kind='provider' AND data->>'nativeEndpoint' IS NOT NULL
         AND data->>'inactive' IS NOT 1 ORDER BY id!='native',data->>'name',id",[])
}

pub fn catalog(db: &Connection, args: &Value) -> Result<Vec<Value>> {
    if !providers(db)?.iter().any(|p| p["id"] == args["providerId"]) {
        return Err(UNAVAILABLE.into());
    }
    let limit = args["limit"].as_i64().unwrap_or(100).clamp(1, 100);
    let offset = args["offset"].as_i64().unwrap_or_default().max(0);
    let search = format!("%{}%", text(args, "search").to_lowercase());
    rows(
        db,
        sql::SEARCH,
        params![text(args, "providerId"), search, "", limit, offset],
    )
}

fn policy(db: &Connection) -> Result<Value> {
    if let Some(value) = db
        .query_row("SELECT data FROM release_policy", [], |r| r.get(0))
        .optional()?
    {
        return Ok(value);
    }
    let model = db
        .query_row(
            "SELECT data->>'defaultModel' FROM model_catalog WHERE kind='provider'
        AND id='native' AND data->>'nativeEndpoint' IS NOT NULL",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    let mut config = json!({"revision":0,"configured":false,"presets":[],"defaults":{}});
    if let Some(model) = model {
        let main = json!({"providerId":"native","modelId":model,"reasoningLevel":effort::resolve("openai",&model,"","",false)});
        config["presets"] = json!([main]);
        config["defaults"]["main"] = main;
    }
    Ok(config)
}

fn personal(db: &Connection, owner: &str) -> Result<Value> {
    Ok(db
        .query_row(
            "SELECT value FROM settings WHERE name=?",
            [format!("model_defaults:chat:{owner}")],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_else(|| json!({})))
}

pub fn settings(db: &Connection, owner: &str, personal_only: bool) -> Result<Value> {
    let mut defaults = personal(db, owner)?;
    let policy = if personal_only {
        // Imported releases may refer to a different transport. Never offer a
        // stale choice here or rewrite the installation policy on a user save.
        let choices = released(db)?;
        for role in ["main", "approver"] {
            if !choices.iter().any(|m| same(m, &defaults[role])) {
                defaults[role] = json!({});
            }
        }
        json!({"configured":true,"presets":choices})
    } else {
        policy(db)?
    };
    Ok(
        json!({"modelPresetPolicy":policy,"personalModelDefaults":defaults,"modelProviders":providers(db)?}),
    )
}

pub fn supported(model: &Value) -> String {
    model["reasoningLevels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn current(db: &Connection, a: &Value) -> Result<Value> {
    let choices = json!([
        chat::project(a,"providerId modelId"),
        {"providerId":a.get("approverProviderId").unwrap_or(&a["providerId"]),
         "modelId":a.get("approverModelId").filter(|v|*v!="").unwrap_or(&a["modelId"])}
    ]);
    let mut details = rows(db, sql::DESCRIBE, [choices])?;
    for (model, field) in details
        .iter_mut()
        .zip(["reasoningLevel", "approverReasoningLevel"])
    {
        model["reasoningLevel"] = effort::resolve(
            "openai",
            text(model, "modelId"),
            &supported(model),
            text(a, field),
            field == "approverReasoningLevel",
        )
        .into();
    }
    Ok(json!({"main":details[0],"approver":details[1]}))
}

/// Check release and endpoint identity together. An edited URL never
/// redirects a saved conversation, reviewer or service automatically.
fn binding(db: &Connection, choice: &Value) -> Result<(String, Value)> {
    let provider = text(choice, "providerId");
    if !endpoint::managed(provider) {
        return Err(UNAVAILABLE.into());
    }
    db.query_row(
        "SELECT p.data->>'nativeEndpoint',m.data FROM discovered_models m JOIN model_catalog p
            ON p.kind='provider' AND p.id=m.provider_id WHERE m.provider_id=?1 AND m.model_id=?2
            AND p.data->>'nativeEndpoint' IS NOT NULL AND p.data->>'inactive' IS NOT 1 AND CASE WHEN EXISTS(SELECT 1 FROM conversation_policy)
                THEN EXISTS(SELECT 1 FROM released_models r WHERE r.provider_id=m.provider_id AND r.model_id=?2)
                ELSE p.id='native' AND p.data->>'defaultModel'=?2 END",
        params![provider,text(choice,"modelId")],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(UNAVAILABLE.into())
}

pub fn available(db: &Connection, agent: &Value) -> Result<()> {
    if agent["nativeEndpoint"] != binding(db, agent)?.0 {
        return Err(UNAVAILABLE.into());
    }
    Ok(())
}

pub fn start(db: &Connection, user: &str) -> Result<Value> {
    let providers = providers(db)?;
    if providers.is_empty() {
        return Ok(json!({"connected":false}));
    }
    let mut agent = json!({});
    defaults(db, user, &mut agent, &Value::Null)?;
    let kind = providers
        .iter()
        .find(|p| p["id"] == agent["providerId"])
        .map(|p| &p["kind"]);
    Ok(
        json!({"connected":true,"model":agent["modelId"],"providerId":agent["providerId"],"providerKind":kind}),
    )
}

pub fn released(db: &Connection) -> Result<Vec<Value>> {
    let config = policy(db)?;
    let public = config["presets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| chat::project(m, "providerId modelId reasoningLevel"))
        .collect::<Vec<_>>();
    let choices = rows(db, sql::DESCRIBE, [json!(public)])?;
    let installed = providers(db)?;
    Ok(choices
        .into_iter()
        .filter(|m| m["known"] == 1 && installed.iter().any(|p| p["id"] == m["providerId"]))
        .collect())
}

pub const PRIVATE: &str = "native_private";
pub const HUMANIZER: &str = "native_humanizer";

/// Both optional services use the installed endpoint, with explicit model
/// selection. A different endpoint or revoked release disables the choice.
pub fn selected(db: &Connection, name: &str) -> Result<Value> {
    let mut choice: Value = db
        .query_row("SELECT value FROM settings WHERE name=?", [name], |r| {
            r.get(0)
        })
        .optional()?
        .unwrap_or_else(|| json!({}));
    if choice["modelId"].is_string() {
        match binding(db, &choice) {
            Ok((address, model)) if choice["nativeEndpoint"] == address => {
                choice["reasoningLevels"] = model["reasoningLevels"].clone();
                return Ok(choice);
            }
            Ok(_) => (),
            Err(Error::Invalid(_)) => (),
            Err(e) => return Err(e),
        }
    }
    Ok(json!({}))
}

pub fn private_choice(db: &Connection, requested: Option<&Value>) -> Result<Value> {
    let default = selected(db, PRIVATE)?;
    let Some(choice) = requested else {
        return Ok(default);
    };
    if text(&default, "modelId").is_empty() {
        return Err(UNAVAILABLE.into());
    }
    let mut result = json!({});
    assign(db, &mut result, choice, false)?;
    result["reasoningLevels"] = binding(db, choice)?.1["reasoningLevels"].clone();
    Ok(result)
}

pub fn service_options(db: &Connection, name: &str) -> Result<Value> {
    let current = selected(db, name)?;
    let choices = released(db)?;
    Ok(json!({"choice":chat::project(&current,"providerId modelId"),"choices":choices}))
}

pub fn configure(
    db: &Connection,
    name: &str,
    choice: &Value,
    runner: &turns::Runner,
) -> Result<Value> {
    let mut model = json!({});
    if choice != &json!({}) {
        assign(db, &mut model, choice, false)?;
        if name == PRIVATE {
            let endpoint = runner
                .config
                .resolve(text(&model, "providerId"), text(&model, "nativeEndpoint"))?;
            if !tor::Tor::supports(&endpoint) && runner.routes.vpn.is_none() {
                return Err("Für private Chats ist VPN oder Tor erforderlich.".into());
            }
        }
    }
    db.execute("INSERT INTO settings(name,value) VALUES(?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
        params![name,model])?;
    Ok(json!(true))
}

pub fn options(db: &Connection, agent: &Value) -> Result<Value> {
    let mut choices = released(db)?;
    let destinations=db.prepare("SELECT id, data->>'nativeEndpoint' FROM model_catalog WHERE kind='provider' AND data->>'nativeEndpoint' IS NOT NULL")?
        .query_map([],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<HashMap<String,String>>>()?;
    for m in &mut choices {
        if let Some(address) = destinations.get(text(m, "providerId"))
            && (agent["providerId"] != m["providerId"] || agent["nativeEndpoint"] != *address)
        {
            m["confirmDestination"] = json!(address);
        }
    }
    Ok(
        json!({"conversationModels":current(db,agent)?,"conversationModelPresets":choices,"modelProviders":[]}),
    )
}

pub fn save(db: &Connection, args: &Value, owner: Option<&str>) -> Result<Value> {
    let tx = db.unchecked_transaction()?;
    let mut choices = if owner.is_some() {
        json!(released(&tx)?)
    } else {
        args["presets"].clone()
    };
    let list = choices
        .as_array_mut()
        .filter(|v| v.len() <= 1000)
        .ok_or("Ungültige Modellfreigaben")?;
    let count = list.len();
    for role in ["main", "approver"] {
        list.push(args["defaults"][role].clone());
    }
    let installed = providers(&tx)?;
    for choice in list.iter_mut() {
        if choice.is_null() {
            *choice = json!({});
        }
        if !choice.is_object() {
            return Err(UNAVAILABLE.into());
        }
        *choice = json!({"modelId":text(choice,"modelId"),"providerId":text(choice,"providerId"),"reasoningLevel":text(choice,"reasoningLevel")});
        if choice["providerId"] != "" && !installed.iter().any(|p| p["id"] == choice["providerId"])
        {
            return Err(UNAVAILABLE.into());
        }
    }
    let revision = if owner.is_some() {
        0
    } else {
        args["revision"]
            .as_i64()
            .and_then(|i| i32::try_from(i).ok())
            .ok_or("Ungültige Version")?
    };
    let checked: String = tx.query_row(sql::RELEASES, params![choices, false], |r| r.get(0))?;
    let saved = publish(&checked, revision, count).map_err(|_| UNAVAILABLE)?;
    let result = if let Some(user) = owner {
        let policy: Value = serde_json::from_str(&saved).map_err(|_| Error::Internal)?;
        tx.execute("INSERT INTO settings(name,value) VALUES(?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
            params![format!("model_defaults:chat:{user}"),policy["defaults"]])?;
        policy["defaults"].clone()
    } else {
        if policy(&tx)?["revision"] != revision {
            return Err("Freigaben wurden geändert. Bitte neu öffnen.".into());
        }
        tx.execute("INSERT INTO release_policy(data) VALUES(?)", [saved])?;
        policy(&tx)?
    };
    tx.commit()?;
    Ok(result)
}

pub fn assign(db: &Connection, a: &mut Value, choice: &Value, review: bool) -> Result<()> {
    if review && choice["providerId"] == "" && choice["modelId"] == "" {
        for field in [
            "approverModelId",
            "approverReasoningLevel",
            "approverProviderId",
            "approverEndpoint",
        ] {
            a.as_object_mut().unwrap().remove(field);
        }
        return Ok(());
    }
    let (address, model) = binding(db, choice)?;
    let config = policy(db)?;
    let initial = config["presets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| same(m, choice))
        .ok_or(UNAVAILABLE)?;
    let level = effort::select(
        "openai",
        text(choice, "modelId"),
        &supported(&model),
        text(choice, "reasoningLevel"),
        Some(text(initial, "reasoningLevel")),
        review,
    )?;
    if review {
        a["approverProviderId"] = choice["providerId"].clone();
        a["approverEndpoint"] = address.into();
    } else {
        // Older conversations stored an explicit reviewer on the primary server.
        if !text(a, "approverModelId").is_empty() && a["approverProviderId"].is_null() {
            a["approverProviderId"] = a["providerId"].clone();
            a["approverEndpoint"] = a["nativeEndpoint"].clone();
        }
        a["providerId"] = choice["providerId"].clone();
        a["nativeEndpoint"] = address.into();
    }
    a[if review { "approverModelId" } else { "modelId" }] = choice["modelId"].clone();
    a[if review {
        "approverReasoningLevel"
    } else {
        "reasoningLevel"
    }] = level.into();
    Ok(())
}

pub fn defaults(db: &Connection, user: &str, agent: &mut Value, explicit: &Value) -> Result<()> {
    let config = policy(db)?;
    let local = personal(db, user)?;
    for role in ["main", "approver"] {
        if role == "main" && !explicit.is_null() {
            assign(db, agent, explicit, false)?;
            continue;
        }
        for item in [&local[role], &config["defaults"][role]] {
            if same(item, item) {
                match assign(db, agent, item, role == "approver") {
                    Ok(()) => break,
                    Err(Error::Invalid(_)) => continue,
                    Err(other) => return Err(other),
                }
            }
        }
        if role == "main"
            && text(agent, "modelId").is_empty()
            && let Some(model) = released(db)?.first()
        {
            assign(db, agent, model, false)?;
        }
    }
    Ok(())
}
