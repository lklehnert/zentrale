//! Fetch outside SQLite. Recheck both the administrator and the exact
//! connection before publishing. A failed refresh never empties the catalog.
use super::*;
use tokio::io::AsyncReadExt;

const FAILED: &str =
    "Der Modellkatalog konnte nicht geladen werden. Die bisherige Liste bleibt erhalten.";
const LIMIT: u64 = 8 * 1024 * 1024;

async fn fetch(e: &endpoint::Endpoint) -> Result<String> {
    let base = e.url.strip_suffix("/chat/completions").ok_or(FAILED)?;
    let query = zentrale_engine::catalog::chat_models_query(e.kind());
    let mut child = e
        .request(None)
        .map_err(|_| FAILED)?
        .args([
            "--max-time",
            "30",
            "--write-out",
            "\n%{http_code}",
            "--url",
            &format!("{base}/models{query}"),
        ])
        .spawn()
        .map_err(|_| FAILED)?;
    let mut body = String::new();
    child
        .stdout
        .take()
        .ok_or(FAILED)?
        .take(LIMIT + 1)
        .read_to_string(&mut body)
        .await
        .map_err(|_| FAILED)?;
    if body.len() as u64 > LIMIT
        || !child.wait().await.is_ok_and(|status| status.success())
        || !body.ends_with("\n200")
    {
        return Err(FAILED.into());
    }
    body.truncate(body.len() - 4);
    Ok(body)
}

pub async fn refresh(app: &App, headers: HeaderMap, req: Request) -> Result<Value> {
    let endpoint = {
        let store = app.store()?;
        let user = app.require(&store.db, &headers)?;
        let provider = text(&req.variables, "providerId");
        models::manage_provider(&store.db, &user, provider)?;
        app.turns
            .config
            .provider(provider, Some(text(&user, "id")))?
    };
    let plan = if endpoint.chatgpt() {
        let access = chatgpt::access(app, &endpoint, Network::Direct).await?;
        Some(chatgpt::catalog(&access).await?)
    } else {
        None
    };
    let raw = if plan.is_none() {
        fetch(&endpoint).await?
    } else {
        String::new()
    };
    let app = app.clone();
    blocking(move || {
        let kind = endpoint.kind();
        let mut page = if let Some(mut rows) = plan {
            for row in rows.as_array_mut().ok_or(FAILED)? {
                row["providerId"] = json!(endpoint.provider);
            }
            json!({"models":rows})
        } else {
            let page = zentrale_engine::catalog::page(kind, "api", &endpoint.provider, &raw, false)
                .ok_or(FAILED)?;
            serde_json::from_str(&page).map_err(|_| FAILED)?
        };
        let list = page["models"]
            .as_array_mut()
            .filter(|l| (1..=10000).contains(&l.len()))
            .ok_or(FAILED)?;
        for model in list.iter_mut() {
            let id = text(model, "id");
            if id.len() > 256
                || id.trim() != id
                || id.chars().any(char::is_control)
                || text(model, "name").len() > 1024
            {
                return Err(FAILED.into());
            }
            if model["reasoningLevels"].is_null() {
                model["reasoningLevels"] = json!(levels(id));
            }
            model["discovered"] = true.into();
        }
        let mut store = app.store()?;
        let user = app.require(&store.db, &headers)?;
        models::manage_provider(&store.db, &user, &endpoint.provider)?;
        if !app.turns.config.active(&endpoint) {
            return Err(FAILED.into());
        }
        if req.query == "testProvider" {
            return Ok(
                json!({"testProvider":list.iter().any(|m|m["id"]==req.variables["modelId"])}),
            );
        }
        let tx = store.db.transaction()?;
        super::publish_catalog(&tx, &endpoint, Some(&page["models"])).map_err(|_| FAILED)?;
        tx.commit()?;
        app.permissions.send_replace(());
        app.changed.send_replace(());
        Ok(json!({"refreshModels":true}))
    })
    .await
}

pub fn metadata(db: &Connection, user: &Value, args: &Value) -> Result<Value> {
    let provider = text(args, "providerId");
    models::manage_provider(db, user, provider)?;
    let model = text(args, "modelId");
    let input = &args["input"];
    let window = input["contextWindow"]
        .as_i64()
        .filter(|n| (1024..=10000000).contains(n))
        .ok_or("Ungültiges Kontextfenster.")?;
    let mut data = json!({"contextWindow":window,"pricesKnown":input["pricesKnown"]==true});
    if data["pricesKnown"] == true {
        for field in ["inputPrice", "outputPrice", "cachedPrice"] {
            let value = if field == "cachedPrice" && input[field].is_null() {
                &input["inputPrice"]
            } else {
                &input[field]
            };
            data[field] = json!(
                value
                    .as_f64()
                    .filter(|v| (0.0..=1e9).contains(v))
                    .ok_or("Ungültiger Tokenpreis.")?
            );
        }
    }
    if !endpoint::managed(provider)
        || db.execute(
            "INSERT INTO model_estimates(provider_id,model_id,data)
         SELECT provider_id,model_id,?3 FROM discovered_models JOIN model_catalog p
            ON p.kind='provider' AND p.id=provider_id AND p.data->>'nativeEndpoint' IS NOT NULL AND p.data->>'inactive' IS NOT 1
            WHERE provider_id=?1 AND model_id=?2
         ON CONFLICT(provider_id,model_id) DO UPDATE SET data=excluded.data",
            params![provider, model, data],
        )? != 1
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(json!(true))
}
