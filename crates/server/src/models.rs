//! The installed endpoint defines what can be selected. Administrators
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
pub fn install(db: &mut Connection, runner: &turns::Runner) -> database::Result<()> {
    let tx = db.transaction()?;
    let installed=tx.query_row(
        "SELECT coalesce(data->>'nativeEndpoint','') FROM model_catalog WHERE kind='provider' AND id='native'",
        [],|r|r.get::<_,String>(0)).optional()?;
    if installed.as_deref() == Some("") {
        if runner.model().is_empty() {
            return Ok(());
        }
        return Err("an imported provider already uses the reserved ID native".into());
    }
    let more = env::var("ZENTRALE_MODELS").unwrap_or_default();
    if runner.model().is_empty() && !more.is_empty() {
        return Err("missing ZENTRALE_MODEL".into());
    }
    let mut list = Vec::new();
    for model in std::iter::once(runner.model())
        .chain(more.split(',').map(str::trim))
        .filter(|m| !m.is_empty())
    {
        if model.len() > 256 || model.chars().any(char::is_control) || list.len() >= 1000 {
            return Err("invalid model catalog".into());
        }
        list.push(
            json!({"id":model,"providerId":"native","name":model,"reasoningLevels":levels(model)}),
        );
    }
    if installed.is_some() {
        tx.execute(
            "DELETE FROM discovered_models WHERE provider_id='native'",
            [],
        )?;
        tx.execute(
            "DELETE FROM model_catalog WHERE kind='provider' AND id='native'",
            [],
        )?;
    } else if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM discovered_models WHERE provider_id='native')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Err("unbound imported models use the reserved provider ID native".into());
    }
    if !list.is_empty() {
        let provider = json!({"id":"native","name":runner.provider_name(),"kind":"openai","authMode":"api",
            "defaultModel":runner.model(),"nativeEndpoint":runner.destination()});
        tx.execute(
            "INSERT INTO model_catalog(kind,id,data) VALUES('provider','native',?)",
            [provider],
        )?;
        tx.execute(sql::PUBLISH, params!["native", json!(list)])?;
        tx.execute(sql::READY, ["native"])?;
        if !runner.private_model.is_empty() {
            let initial = json!({"providerId":"native","modelId":runner.private_model,"nativeEndpoint":runner.destination()});
            tx.execute(
                "INSERT INTO settings(name,value) VALUES(?,?) ON CONFLICT(name) DO NOTHING",
                params![PRIVATE, initial],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn providers(db: &Connection) -> Result<Vec<Value>> {
    rows(db,"SELECT json_object('id',id,'kind',data->>'kind','name',data->>'name','personal',json('false'))
        FROM model_catalog WHERE kind='provider' AND id='native' AND data->>'nativeEndpoint' IS NOT NULL",[])
}

pub fn catalog(db: &Connection, args: &Value) -> Result<Vec<Value>> {
    if args["providerId"] != "native" || providers(db)?.is_empty() {
        return Err(UNAVAILABLE.into());
    }
    let limit = args["limit"].as_i64().unwrap_or(100).clamp(1, 100);
    let offset = args["offset"].as_i64().unwrap_or_default().max(0);
    let search = format!("%{}%", text(args, "search").to_lowercase());
    rows(
        db,
        sql::SEARCH,
        params!["native", search, "", limit, offset],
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

fn describe(model: &str, level: &str, review: bool) -> Value {
    json!({"providerId":"native","modelId":model,"providerKind":"openai","providerName":"Chat Completions",
        "reasoningLevel":effort::resolve("openai",model,"",level,review),"reasoningLevels":levels(model)})
}

pub fn current(db: &Connection, a: &Value) -> Result<Value> {
    let main = text(a, "modelId");
    let review = a["approverModelId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(main);
    let mut active = json!({"main":describe(main,text(a,"reasoningLevel"),false),
        "approver":describe(review,text(a,"approverReasoningLevel"),true)});
    if a["providerId"] != "native" || !a["nativeEndpoint"].is_string() {
        for role in ["main", "approver"] {
            active[role]["providerId"] = a["providerId"].clone();
        }
        let details = rows(
            db,
            sql::DESCRIBE,
            [json!([active["main"], active["approver"]])],
        )?;
        for (role, m) in ["main", "approver"].iter().zip(details) {
            active[*role] = m;
        }
    }
    Ok(active)
}

pub fn available(db: &Connection, agent: &Value) -> Result<()> {
    let model = text(agent, "modelId");
    if agent["providerId"]!="native" || !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM discovered_models m JOIN model_catalog p
            ON p.kind='provider' AND p.id=m.provider_id WHERE m.provider_id='native' AND m.model_id=?1
            AND p.data->>'nativeEndpoint'=?2 AND CASE WHEN EXISTS(SELECT 1 FROM conversation_policy)
                THEN EXISTS(SELECT 1 FROM released_models r WHERE r.provider_id=m.provider_id AND r.model_id=?1)
                ELSE p.data->>'defaultModel'=?1 END)",
        params![model,text(agent,"nativeEndpoint")],|r|r.get::<_,bool>(0))?{return Err(UNAVAILABLE.into())}
    Ok(())
}

/// Resolve the same default as create() before the first message is sent.
pub fn start(db: &Connection, user: &str) -> Result<Value> {
    let endpoint: Option<String> = db
        .query_row(
            "SELECT data->>'nativeEndpoint' FROM model_catalog
        WHERE kind='provider' AND id='native' AND data->>'nativeEndpoint' IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let Some(endpoint) = endpoint else {
        return Ok(json!({"connected":false}));
    };
    let mut agent = json!({"providerId":"native","nativeEndpoint":endpoint});
    defaults(db, user, &mut agent, &Value::Null)?;
    Ok(json!({"connected":true,"model":agent["modelId"]}))
}

pub fn released(db: &Connection) -> Result<Vec<Value>> {
    let config = policy(db)?;
    let Some(provider) = providers(db)?.pop() else {
        return Ok(Vec::new());
    };
    let installed: std::collections::HashSet<String> = db
        .prepare("SELECT model_id FROM discovered_models WHERE provider_id='native'")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(config["presets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["providerId"] == "native" && installed.contains(text(m, "modelId")))
        .map(|m| {
            let mut item = describe(text(m, "modelId"), text(m, "reasoningLevel"), false);
            item["providerName"] = provider["name"].clone();
            item
        })
        .collect())
}

pub const PRIVATE: &str = "native_private";
pub const HUMANIZER: &str = "native_humanizer";

/// Both optional services use the installed endpoint, with explicit model
/// selection. A different endpoint or revoked release disables the choice.
pub fn selected(db: &Connection, name: &str) -> Result<Value> {
    let choice: Value = db
        .query_row("SELECT value FROM settings WHERE name=?", [name], |r| {
            r.get(0)
        })
        .optional()?
        .unwrap_or_else(|| json!({}));
    if choice["modelId"].is_string() {
        match available(db, &choice) {
            Ok(()) => return Ok(choice),
            Err(Error::Invalid(_)) => (),
            Err(e) => return Err(e),
        }
    }
    Ok(json!({}))
}

pub fn service_options(db: &Connection, name: &str) -> Result<Value> {
    let current = selected(db, name)?;
    Ok(json!({"choice":chat::project(&current,"providerId modelId"),"choices":released(db)?}))
}

pub fn configure(
    db: &Connection,
    name: &str,
    choice: &Value,
    runner: &turns::Runner,
) -> Result<Value> {
    let mut model = json!({});
    if choice != &json!({}) {
        if name == PRIVATE && runner.vpn.is_none() {
            return Err("Für private Chats fehlt die VPN-Konfiguration.".into());
        }
        model = json!({"providerId":"native","nativeEndpoint":runner.destination()});
        assign(db, &mut model, choice, false)?;
    }
    db.execute("INSERT INTO settings(name,value) VALUES(?,?) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
        params![name,model])?;
    Ok(json!(true))
}

pub fn options(db: &Connection, agent: &Value) -> Result<Value> {
    Ok(
        json!({"conversationModels":current(db,agent)?,"conversationModelPresets":released(db)?,"modelProviders":[]}),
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
    for choice in list.iter_mut() {
        if choice.is_null() {
            *choice = json!({});
        }
        if !choice.is_object() {
            return Err(UNAVAILABLE.into());
        }
        *choice = json!({"modelId":text(choice,"modelId"),"providerId":text(choice,"providerId"),"reasoningLevel":text(choice,"reasoningLevel")});
        if !matches!(text(choice, "providerId"), "native" | "") {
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
        a.as_object_mut().unwrap().remove("approverModelId");
        a.as_object_mut().unwrap().remove("approverReasoningLevel");
        return Ok(());
    }
    if a["providerId"] != "native" || choice["providerId"] != "native" {
        return Err(UNAVAILABLE.into());
    }
    let candidate = json!({"providerId":"native","modelId":choice["modelId"],"nativeEndpoint":a["nativeEndpoint"]});
    available(db, &candidate)?;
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
        "",
        text(choice, "reasoningLevel"),
        Some(text(initial, "reasoningLevel")),
        review,
    )?;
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
            if same(item, item) && item["providerId"] == "native" {
                match assign(db, agent, item, role == "approver") {
                    Ok(()) => break,
                    Err(Error::Invalid(_)) => continue,
                    Err(other) => return Err(other),
                }
            }
        }
    }
    Ok(())
}
