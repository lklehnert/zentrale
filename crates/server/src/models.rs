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
        if runner.url.is_empty() {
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
        let provider = json!({"id":provider_id,"name":runner.provider_name(),"kind":runner.kind(),"brand":runner.brand(),"authMode":if runner.chatgpt() {"chatgpt"} else {"api"},
            "defaultModel":runner.model,"nativeEndpoint":runner.destination(),"ownerId":runner.owner});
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
pub(super) fn publish_catalog(
    db: &Connection,
    e: &endpoint::Endpoint,
    discovered: Option<&Value>,
) -> database::Result<()> {
    db.execute("DELETE FROM discovered_models WHERE provider_id=? AND (? OR coalesce(data->>'discovered',0)=0)",params![e.provider,discovered.is_some()])?;
    if let Some(page) = discovered {
        db.execute(sql::PUBLISH, params![e.provider, page])?;
    }
    if !e.chatgpt() {
        let models: Vec<_> = e
            .model_ids()
            .map(|id| json!({"id":id,"providerId":e.provider,"name":id,"reasoningLevels":levels(id)}))
            .collect();
        db.execute(
            "INSERT OR IGNORE INTO discovered_models(provider_id,model_id,data)
        SELECT ?1,value->>'id',value FROM json_each(?2)",
            params![e.provider, json!(models)],
        )?;
    }
    db.execute(sql::READY, [&e.provider])?;
    Ok(())
}

mod discovery;
pub use discovery::{metadata, refresh};

pub fn providers(db: &Connection, owner: Option<&str>) -> Result<Vec<Value>> {
    rows(
        db,
        "SELECT json_object('id',id,'kind',data->>'kind','name',data->>'name',
            'personal',json(iif(coalesce(owner_id,'')<>'','true','false')))
        FROM model_catalog WHERE kind='provider' AND data->>'nativeEndpoint' IS NOT NULL
         AND data->>'inactive' IS NOT 1 AND coalesce(owner_id,'') IN ('',?1)
         ORDER BY id!='native',data->>'name',id",
        [owner.unwrap_or_default()],
    )
}

pub fn manage_provider(db: &Connection, user: &Value, id: &str) -> Result<()> {
    let owner = text(user, "id");
    let available: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM model_catalog WHERE kind='provider' AND id=?1
           AND data->>'nativeEndpoint' IS NOT NULL AND data->>'inactive' IS NOT 1
           AND (owner_id=?2 OR (coalesce(owner_id,'')='' AND ?3)))",
        params![id, owner, user["role"] == "admin"],
        |row| row.get(0),
    )?;
    if available {
        Ok(())
    } else {
        Err(UNAVAILABLE.into())
    }
}

pub fn catalog(db: &Connection, user: &Value, args: &Value) -> Result<Vec<Value>> {
    let provider = text(args, "providerId");
    manage_provider(db, user, provider)?;
    let limit = args["limit"].as_i64().unwrap_or(100).clamp(1, 100);
    let offset = args["offset"].as_i64().unwrap_or_default().max(0);
    let search = format!("%{}%", text(args, "search").to_lowercase());
    rows(
        db,
        sql::SEARCH,
        params![provider, search, "", limit, offset],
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
        AND id='native' AND data->>'nativeEndpoint' IS NOT NULL AND data->>'defaultModel'<>''",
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
        let choices = released(db, Some(owner))?;
        for role in ["main", "approver"] {
            if !choices.iter().any(|m| same(m, &defaults[role])) {
                defaults[role] = json!({});
            }
        }
        // The personal picker shows the inherited choice. Only expose
        // references to released models that this account can use.
        let shared = policy(db)?;
        let mut inherited = json!({});
        for role in ["main", "approver"] {
            let reference = &shared["defaults"][role];
            if let Some(item) = choices.iter().find(|m| same(m, reference)) {
                inherited[role] = chat::project(item, "providerId modelId");
            }
        }
        json!({"configured":true,"presets":choices,"defaults":inherited})
    } else {
        let mut policy = policy(db)?;
        policy["presets"] = json!(rows(db, sql::DESCRIBE, [&policy["presets"]])?);
        policy
    };
    let providers = providers(db, personal_only.then_some(owner))?;
    Ok(
        json!({"modelPresetPolicy":policy,"personalModelDefaults":defaults,"modelProviders":providers}),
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

pub fn response_name(db: &Connection, provider: &str, model: &str) -> Result<String> {
    Ok(db
        .query_row(
            "SELECT name FROM discovered_models WHERE provider_id=? AND model_id=?",
            [provider, model],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| model.to_owned()))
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
fn binding(db: &Connection, choice: &Value, owner: Option<&str>) -> Result<(String, Value, bool)> {
    let provider = text(choice, "providerId");
    if !endpoint::managed(provider) {
        return Err(UNAVAILABLE.into());
    }
    db.query_row(
        "SELECT p.data->>'nativeEndpoint',m.data,coalesce(p.owner_id,'')<>'' FROM discovered_models m
         JOIN model_catalog p ON p.kind='provider' AND p.id=m.provider_id WHERE m.provider_id=?1 AND m.model_id=?2
           AND p.data->>'nativeEndpoint' IS NOT NULL AND p.data->>'inactive' IS NOT 1
           AND CASE WHEN coalesce(p.owner_id,'')<>'' THEN
             p.owner_id=?3
           WHEN EXISTS(SELECT 1 FROM conversation_policy) THEN
             EXISTS(SELECT 1 FROM released_models r WHERE r.provider_id=m.provider_id AND r.model_id=?2)
           ELSE p.id='native' AND p.data->>'defaultModel'=?2 END",
        params![provider,text(choice,"modelId"),owner],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(UNAVAILABLE.into())
}

pub fn available(db: &Connection, agent: &Value, owner: Option<&str>) -> Result<()> {
    if agent["nativeEndpoint"] != binding(db, agent, owner)?.0 {
        return Err(UNAVAILABLE.into());
    }
    Ok(())
}

pub fn start(db: &Connection, user: &str) -> Result<Value> {
    let providers = providers(db, Some(user))?;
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
        json!({"connected":!text(&agent,"modelId").is_empty(),"model":agent["modelId"],"providerId":agent["providerId"],"providerKind":kind,"reasoningLevel":agent["reasoningLevel"]}),
    )
}

pub fn released(db: &Connection, owner: Option<&str>) -> Result<Vec<Value>> {
    let config = policy(db)?;
    let mut public = config["presets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| chat::project(m, "providerId modelId reasoningLevel"))
        .collect::<Vec<_>>();
    if let Some(owner) = owner {
        public.extend(rows(
            db,
            "SELECT json_object('providerId',p.id,'modelId',m.model_id)
             FROM model_catalog p JOIN discovered_models m ON m.provider_id=p.id
             WHERE p.kind='provider' AND p.owner_id=?1 AND p.data->>'inactive' IS NOT 1
               AND p.data->>'nativeEndpoint' IS NOT NULL
             ORDER BY p.data->>'name',p.id,m.model_id<>p.data->>'defaultModel',m.model_id",
            [owner],
        )?);
    }
    let choices = rows(db, sql::DESCRIBE, [json!(public)])?;
    let installed = providers(db, owner)?;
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
        match binding(db, &choice, None) {
            Ok((address, model, _)) if choice["nativeEndpoint"] == address => {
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

pub fn private_choice(db: &Connection, owner: &str, requested: Option<&Value>) -> Result<Value> {
    let default = selected(db, PRIVATE)?;
    let Some(choice) = requested else {
        return Ok(default);
    };
    if text(&default, "modelId").is_empty() {
        return Err(UNAVAILABLE.into());
    }
    let mut result = json!({});
    let meta = assign(db, &mut result, choice, false, Some(owner))?;
    result["reasoningLevels"] = meta["reasoningLevels"].clone();
    Ok(result)
}

pub fn service_options(db: &Connection, name: &str) -> Result<Value> {
    let current = selected(db, name)?;
    let choices = released(db, None)?;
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
        assign(db, &mut model, choice, false, None)?;
        if name == PRIVATE {
            let endpoint = runner.config.resolve(
                text(&model, "providerId"),
                text(&model, "nativeEndpoint"),
                None,
            )?;
            if !tor::Tor::supports(&endpoint) && runner.routes.vpn.route().is_none() {
                return Err("Für private Chats ist VPN oder Tor erforderlich.".into());
            }
        }
    }
    db.execute("INSERT INTO settings(name,value) VALUES(?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
        params![name,model])?;
    Ok(json!(true))
}

pub fn options(db: &Connection, agent: &Value, owner: &str) -> Result<Value> {
    let mut choices = released(db, Some(owner))?;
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
    if let Some(owner) = owner {
        let defaults = save_personal_defaults(&tx, owner, &args["defaults"])?;
        tx.commit()?;
        return Ok(defaults);
    }
    let mut choices = args["presets"].clone();
    let list = choices
        .as_array_mut()
        .filter(|v| v.len() <= 1000)
        .ok_or("Ungültige Modellfreigaben")?;
    let count = list.len();
    for role in ["main", "approver"] {
        list.push(args["defaults"][role].clone());
    }
    let installed = providers(&tx, None)?;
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
    let revision = args["revision"]
        .as_i64()
        .and_then(|i| i32::try_from(i).ok())
        .ok_or("Ungültige Version")?;
    let checked: String = tx.query_row(sql::RELEASES, params![choices, false], |r| r.get(0))?;
    let saved = publish(&checked, revision, count).map_err(|_| UNAVAILABLE)?;
    if policy(&tx)?["revision"] != revision {
        return Err("Freigaben wurden geändert. Bitte neu öffnen.".into());
    }
    tx.execute("INSERT INTO release_policy(data) VALUES(?)", [saved])?;
    let result = policy(&tx)?;
    tx.commit()?;
    Ok(result)
}

fn save_personal_defaults(db: &Connection, owner: &str, defaults: &Value) -> Result<Value> {
    let mut saved = json!({});
    for role in ["main", "approver"] {
        let choice = &defaults[role];
        if choice.is_null()
            || choice
                .as_object()
                .is_some_and(|fields| fields.values().all(|value| value.as_str() == Some("")))
        {
            continue;
        }
        let review = role == "approver";
        let mut agent = json!({});
        assign(db, &mut agent, choice, review, Some(owner))?;
        saved[role] = if review {
            json!({"providerId":agent["approverProviderId"], "modelId":agent["approverModelId"],
                "reasoningLevel":agent["approverReasoningLevel"]})
        } else {
            chat::project(&agent, "providerId modelId reasoningLevel")
        };
    }
    db.execute("INSERT INTO settings(name,value) VALUES(?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
        params![format!("model_defaults:chat:{owner}"),saved])?;
    Ok(saved)
}

pub fn assign(
    db: &Connection,
    a: &mut Value,
    choice: &Value,
    review: bool,
    owner: Option<&str>,
) -> Result<Value> {
    if review && choice["providerId"] == "" && choice["modelId"] == "" {
        for field in [
            "approverModelId",
            "approverReasoningLevel",
            "approverProviderId",
            "approverEndpoint",
        ] {
            a.as_object_mut().unwrap().remove(field);
        }
        return Ok(Value::Null);
    }
    let (address, model, personal) = binding(db, choice, owner)?;
    let initial = if personal {
        None
    } else {
        let config = policy(db)?;
        let preset = config["presets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| same(m, choice))
            .ok_or(UNAVAILABLE)?;
        Some(text(preset, "reasoningLevel").to_owned())
    };
    let level = effort::select(
        "openai",
        text(choice, "modelId"),
        &supported(&model),
        text(choice, "reasoningLevel"),
        initial.as_deref(),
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
    Ok(model)
}

pub fn defaults(db: &Connection, user: &str, agent: &mut Value, explicit: &Value) -> Result<()> {
    let config = policy(db)?;
    let local = personal(db, user)?;
    for role in ["main", "approver"] {
        if role == "main" && !explicit.is_null() {
            assign(db, agent, explicit, false, Some(user))?;
            continue;
        }
        for item in [&local[role], &config["defaults"][role]] {
            if same(item, item) {
                match assign(db, agent, item, role == "approver", Some(user)) {
                    Ok(_) => break,
                    Err(Error::Invalid(_)) => continue,
                    Err(other) => return Err(other),
                }
            }
        }
        if role == "main"
            && text(agent, "modelId").is_empty()
            && let Some(model) = released(db, Some(user))?.first()
        {
            assign(db, agent, model, false, Some(user))?;
        }
    }
    Ok(())
}
