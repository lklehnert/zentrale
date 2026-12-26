//! The operator can lock the installation to an environment endpoint.
//! Otherwise administrators manage the encrypted connection in SQLite.
//! A turn keeps its original connection across retries and secondary calls.
use super::*;
use zeroize::Zeroize;

const NAME: &str = "native/active-endpoint/v1";
const INVALID: &str = "Bitte Chat-Completions-Adresse, Modell-ID und Zugangsdaten prüfen.";

#[derive(Default, Deserialize, serde::Serialize)]
pub struct Endpoint {
    pub url: String,
    pub model: String,
    pub models: Vec<String>,
    pub key: String,
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        self.key.zeroize()
    }
}

impl Endpoint {
    pub fn destination(&self) -> String {
        accounts::digest(&self.url)
    }
    pub fn provider_name(&self) -> &str {
        match self.url.as_str() {
            "https://openrouter.ai/api/v1/chat/completions" => "OpenRouter",
            _ => "Chat Completions",
        }
    }
    fn valid(&self) -> bool {
        if self.url.is_empty() {
            return self.model.is_empty() && self.models.is_empty() && self.key.is_empty();
        }
        let Ok(uri) = self.url.parse::<Uri>() else {
            return false;
        };
        self.url.len() <= 2048
            && !self.url.contains(['#', '\\'])
            && uri
                .authority()
                .is_some_and(|a| !a.as_str().contains(['@', '%']) && !a.host().is_empty())
            && uri.query().is_none()
            && (uri.scheme_str() == Some("https")
                || uri.scheme_str() == Some("http")
                    && uri.host().is_some_and(|h| LOOPBACK.contains(&h)))
            && self.models.len() < 1000
            && std::iter::once(&self.model)
                .chain(&self.models)
                .all(|s| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
            && self.key.len() <= 4000
            && !self.key.chars().any(char::is_control)
    }
}

pub struct ConnectionConfig {
    locked: bool,
    endpoint: Mutex<Arc<Endpoint>>,
}
impl ConnectionConfig {
    pub fn load(store: &mut Store) -> database::Result<Self> {
        let mut endpoint = Endpoint {
            url: env::var("ZENTRALE_CHAT_URL").unwrap_or_default(),
            model: env::var("ZENTRALE_MODEL").unwrap_or_default(),
            models: env::var("ZENTRALE_MODELS")
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
            key: match env::var_os("ZENTRALE_API_KEY_FILE") {
                Some(path) => Zeroizing::new(std::fs::read_to_string(path)?)
                    .trim()
                    .to_owned(),
                None => String::new(),
            },
        };
        let locked = !endpoint.url.is_empty();
        if !endpoint.valid() {
            return Err("invalid model endpoint, model or key".into());
        }
        if !locked && let Some(data) = store.read(NAME)? {
            endpoint = serde_json::from_slice(&Zeroizing::new(data))?;
            if !endpoint.valid() {
                return Err("invalid saved model endpoint".into());
            }
        }
        Ok(Self {
            locked: locked || env::var_os("ZENTRALE_VPN_IP").is_some(),
            endpoint: Mutex::new(Arc::new(endpoint)),
        })
    }
    pub fn current(&self) -> Arc<Endpoint> {
        self.endpoint.lock().unwrap().clone()
    }
    pub fn display(&self) -> Value {
        let e = self.current();
        json!({"locked":self.locked,"url":if self.locked{""}else{&e.url},"model":e.model,"models":e.models,
            "hasKey":!e.key.is_empty(),"destination":e.destination(),"name":e.provider_name()})
    }
    pub fn update(&self, store: &mut Store, args: &Value) -> Result<Value> {
        if self.locked {
            return Err("Der Modellserver wird über die Serverumgebung verwaltet.".into());
        }
        let mut current = self.endpoint.lock().map_err(|_| Error::Internal)?;
        if args["destination"] != current.destination() {
            return Err("Die Verbindung hat sich geändert. Bitte erneut öffnen.".into());
        }
        let mut next = Endpoint::default();
        if args["disconnect"] != true {
            next.url = text(args, "url").trim().into();
            next.model = text(args, "model").trim().into();
            next.models = serde_json::from_value(args["models"].clone()).map_err(|_| INVALID)?;
            next.key = text(args, "key").trim().into();
            if !next.key.is_empty() && args["removeKey"] == true {
                return Err(
                    "Entweder einen neuen Schlüssel eingeben oder den bisherigen entfernen.".into(),
                );
            }
            if next.key.is_empty() && !current.key.is_empty() && args["removeKey"] != true {
                if next.url != current.url {
                    return Err(
                        "Bei einem Serverwechsel den API-Schlüssel neu eingeben oder entfernen."
                            .into(),
                    );
                }
                next.key.clone_from(&current.key)
            }
            if next.url.is_empty() || !next.valid() || !next.url.ends_with("/chat/completions") {
                return Err(INVALID.into());
            }
            let mut unique = std::collections::HashSet::from([next.model.clone()]);
            next.models.retain(|m| unique.insert(m.clone()));
        }
        let bytes = Zeroizing::new(serde_json::to_vec(&next).map_err(|_| Error::Internal)?);
        store
            .with_credential(
                NAME,
                (!next.url.is_empty()).then_some(bytes.as_slice()),
                |tx| models::install(tx, &next, ""),
            )
            .map_err(
                |_| "Verbindung und Modellkatalog konnten nicht gemeinsam gespeichert werden.",
            )?;
        *current = Arc::new(next);
        Ok(json!(true))
    }
}
