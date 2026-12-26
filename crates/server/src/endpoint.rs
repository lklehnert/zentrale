//! The operator can lock the installation to an environment endpoint.
//! Otherwise administrators manage the encrypted connection in SQLite.
//! A turn keeps its original connection across retries and secondary calls.
use super::*;
use zentrale_engine::provider::{self, Transport};
use zeroize::Zeroize;

mod legacy;
pub mod personal;

const NAME: &str = "native/active-endpoint/v1";
const EXTRA: &str = "native/additional/";
pub const PRIMARY: &str = "native";
fn primary() -> String {
    PRIMARY.into()
}
pub fn managed(provider: &str) -> bool {
    config::valid_id(provider)
}
const INVALID: &str = "Bitte Chat-Completions-Adresse, Modell-ID und Zugangsdaten prüfen.";

#[derive(Default, Deserialize, serde::Serialize)]
pub struct Endpoint {
    #[serde(default = "primary")]
    pub provider: String,
    #[serde(default)]
    pub name: String,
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

// Keep credentials off argv and ignore curlrc, ambient proxies and redirects.
pub fn curl(header: Option<(&str, &str)>) -> std::io::Result<tokio::process::Command> {
    curl_headers(header.as_slice())
}

pub fn curl_headers(headers: &[(&str, &str)]) -> std::io::Result<tokio::process::Command> {
    use std::{io::Write, process::Stdio};
    let mut cmd = tokio::process::Command::new("curl");
    cmd.arg("-q").stderr(Stdio::null());
    if !headers.is_empty() {
        // Keep all headers within PIPE_BUF before the child starts.
        if headers
            .iter()
            .map(|(name, value)| name.len() + value.len() + 3)
            .sum::<usize>()
            > 4096
            || headers
                .iter()
                .any(|(_, value)| value.chars().any(char::is_control))
        {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let (reader, mut writer) = std::io::pipe()?;
        for (name, value) in headers {
            writeln!(writer, "{name}: {value}")?;
        }
        cmd.stderr(Stdio::from(reader))
            .args(["--header", "@/proc/self/fd/2"]);
    }
    cmd.env_clear()
        .args([
            "--silent",
            "--fail",
            "--globoff",
            "--proto",
            "=https,http",
            "--connect-timeout",
            "15",
        ])
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    Ok(cmd)
}

impl Endpoint {
    pub fn request(&self, personal: Option<&str>) -> std::io::Result<tokio::process::Command> {
        let key = personal.unwrap_or(&self.key);
        if key.is_empty() {
            return curl(None);
        }
        let value = Zeroizing::new(format!("Bearer {key}"));
        curl(Some(("Authorization", &value)))
    }
    pub fn destination(&self) -> String {
        accounts::digest(&self.url)
    }
    pub fn provider_name(&self) -> &str {
        if !self.name.is_empty() {
            return &self.name;
        }
        provider::profile(self.kind())
            .filter(|p| p.id != "openai")
            .map_or("Chat Completions", |p| p.name)
    }
    pub fn kind(&self) -> &'static str {
        match self.url.strip_suffix("/chat/completions") {
            Some("https://openrouter.ai/api/v1") => "openrouter",
            Some(base) => provider::PROFILES
                .iter()
                .find(|p| p.transport == Transport::Encrypted && p.endpoint == base)
                .map_or("openai", |p| p.id),
            None => "openai",
        }
    }
    pub fn encrypted(&self) -> bool {
        matches!(self.kind(), "redpill" | "nearai" | "privatemode")
    }
    fn valid(&self) -> bool {
        if self.url.is_empty() {
            return self.model.is_empty() && self.models.is_empty() && self.key.is_empty();
        }
        let Ok(uri) = self.url.parse::<Uri>() else {
            return false;
        };
        self.name.len() <= 100
            && !self.name.chars().any(char::is_control)
            && self.url.len() <= 2048
            && !self.url.contains(['#', '\\'])
            && uri
                .authority()
                .is_some_and(|a| !a.as_str().contains(['@', '%']) && !a.host().is_empty())
            && uri.query().is_none()
            && (self.encrypted() || !uri.host().is_some_and(provider::confidential))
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
    endpoints: Mutex<std::collections::BTreeMap<String, Arc<Endpoint>>>,
}
impl ConnectionConfig {
    pub fn load(store: &mut Store) -> database::Result<Self> {
        let mut endpoint = Endpoint {
            provider: primary(),
            name: String::new(),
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
            if endpoint.provider != PRIMARY || !endpoint.valid() {
                return Err("invalid saved model endpoint".into());
            }
        }
        if !locked {
            legacy::activate(store)?;
        }
        let mut endpoints = std::collections::BTreeMap::new();
        endpoints.insert(primary(), Arc::new(endpoint));
        let names = store
            .db
            .prepare("SELECT name FROM credential_records WHERE name GLOB 'native/additional/*'")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        for name in names {
            let provider = &name[EXTRA.len()..];
            if !managed(provider) || provider == PRIMARY {
                return Err("invalid provider id".into());
            }
            let mut item = Endpoint::default();
            item.provider = provider.into();
            if !locked {
                let bytes = Zeroizing::new(store.read(&name)?.ok_or("missing endpoint")?);
                item = serde_json::from_slice(&bytes)?;
                if item.provider != provider || !item.valid() || item.url.is_empty() {
                    return Err("invalid saved model endpoint".into());
                }
            }
            endpoints.insert(provider.to_owned(), Arc::new(item));
        }
        Ok(Self {
            locked,
            endpoints: Mutex::new(endpoints),
        })
    }
    pub fn install(&self, tx: &Connection, private_model: &str) -> database::Result<()> {
        for endpoint in self.endpoints.lock().unwrap().values() {
            if self.locked && endpoint.provider != PRIMARY {
                // A temporary environment override must not erase saved catalogs or prices.
                tx.execute(
                    "UPDATE model_catalog SET data=json_set(data,'$.inactive',1)
                    WHERE kind='provider' AND id=? AND data->>'nativeEndpoint' IS NOT NULL",
                    [&endpoint.provider],
                )?;
                continue;
            }
            models::install(
                tx,
                endpoint,
                if endpoint.provider == PRIMARY {
                    private_model
                } else {
                    ""
                },
            )?;
        }
        Ok(())
    }
    pub fn current(&self) -> Arc<Endpoint> {
        self.endpoints.lock().unwrap()[PRIMARY].clone()
    }
    pub fn connected(&self) -> bool {
        self.endpoints
            .lock()
            .unwrap()
            .values()
            .any(|e| !e.url.is_empty())
    }
    pub fn provider(&self, provider: &str) -> Result<Arc<Endpoint>> {
        self.endpoints
            .lock()
            .unwrap()
            .get(provider)
            .filter(|e| !e.url.is_empty())
            .cloned()
            .ok_or(INVALID.into())
    }
    pub fn resolve(&self, provider: &str, destination: &str) -> Result<Arc<Endpoint>> {
        self.endpoints
            .lock()
            .unwrap()
            .get(provider)
            .filter(|e| !e.url.is_empty() && e.destination() == destination)
            .cloned()
            .ok_or_else(|| "Das ursprüngliche Modell ist nicht verbunden.".into())
    }
    pub fn active(&self, endpoint: &Arc<Endpoint>) -> bool {
        self.endpoints
            .lock()
            .unwrap()
            .get(&endpoint.provider)
            .is_some_and(|current| Arc::ptr_eq(endpoint, current))
    }
    pub fn display(&self) -> Value {
        let all = self.endpoints.lock().unwrap();
        let show = |e: &Endpoint| {
            json!({"providerId":e.provider,"locked":self.locked,"url":if self.locked{""}else{&e.url},"model":e.model,"models":e.models,
            "kind":e.kind(),"hasKey":!e.key.is_empty(),"destination":e.destination(),"name":e.provider_name(),"label":e.name})
        };
        let mut root = show(&all[PRIMARY]);
        root["additional"] = all
            .values()
            .filter(|e| e.provider != PRIMARY && !e.url.is_empty())
            .map(|e| show(e))
            .collect();
        root
    }
    pub fn update(&self, store: &mut Store, args: &Value) -> Result<Value> {
        if self.locked {
            return Err("Der Modellserver wird über die Serverumgebung verwaltet.".into());
        }
        let mut all = self.endpoints.lock().map_err(|_| Error::Internal)?;
        let create = args["create"] == true;
        let provider = if create {
            if all.len() >= 64 || args["disconnect"] == true || args["providerId"].is_string() {
                return Err(INVALID.into());
            }
            format!("native-{}", id()?)
        } else {
            args.get("providerId")
                .map_or(Some(PRIMARY), Value::as_str)
                .ok_or(INVALID)?
                .to_owned()
        };
        let empty = Endpoint::default();
        let current = if create {
            &empty
        } else {
            all.get(&provider).ok_or(INVALID)?.as_ref()
        };
        if !create && args["destination"] != current.destination() {
            return Err("Die Verbindung hat sich geändert. Bitte erneut öffnen.".into());
        }
        let mut next = Endpoint::default();
        next.provider = provider.clone();
        if args["disconnect"] != true {
            next.name = text(args, "label").trim().to_owned();
            if provider != PRIMARY && next.name.is_empty() {
                return Err(INVALID.into());
            }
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
        if !next.url.is_empty()
            && all.values().any(|e| {
                e.provider != provider
                    && !e.url.is_empty()
                    && e.provider_name().to_lowercase() == next.provider_name().to_lowercase()
            })
        {
            return Err("Dieser Anzeigename wird bereits verwendet.".into());
        }
        let key = if provider == PRIMARY {
            NAME.to_owned()
        } else {
            format!("{EXTRA}{provider}")
        };
        let bytes = Zeroizing::new(serde_json::to_vec(&next).map_err(|_| Error::Internal)?);
        store
            .with_credential(
                &key,
                (!next.url.is_empty()).then_some(bytes.as_slice()),
                |tx| {
                    if next.url.is_empty() {
                        tx.execute(
                            "DELETE FROM credential_records WHERE name GLOB ?",
                            [format!("native/personal/{provider}/*")],
                        )?;
                    }
                    models::install(tx, &next, "")
                },
            )
            .map_err(
                |_| "Verbindung und Modellkatalog konnten nicht gemeinsam gespeichert werden.",
            )?;
        if next.url.is_empty() && provider != PRIMARY {
            all.remove(&provider);
        } else {
            all.insert(provider, Arc::new(next));
        }
        Ok(json!(true))
    }
}
