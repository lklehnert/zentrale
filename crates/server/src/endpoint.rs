//! The operator can lock the installation to an environment endpoint.
//! Otherwise administrators manage the encrypted connection in SQLite.
//! A turn keeps its original connection across retries and secondary calls.
use super::*;
use zentrale_engine::provider;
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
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
        if self.chatgpt() && personal.is_none() {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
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
        provider::chat_kind(
            self.url
                .strip_suffix("/chat/completions")
                .unwrap_or_default(),
        )
    }
    pub fn brand(&self) -> &'static str {
        if self.chatgpt() {
            return "openai";
        }
        let base = self
            .url
            .strip_suffix("/chat/completions")
            .unwrap_or(&self.url);
        provider::PROFILES
            .iter()
            .find(|profile| !profile.endpoint.is_empty() && profile.endpoint == base)
            .map_or("", |profile| profile.id)
    }
    pub fn chatgpt(&self) -> bool {
        self.url == chatgpt::RESPONSES
    }
    pub fn verified(&self, model: &str) -> Option<&'static str> {
        provider::verified(self.kind(), model)
    }
    pub fn visible_to(&self, owner: Option<&str>) -> bool {
        self.owner.is_none() || self.owner.as_deref() == owner
    }

    fn official(&self) -> bool {
        provider::profile(self.kind())
            .is_some_and(|p| self.url.strip_suffix("/chat/completions") == Some(p.endpoint))
    }

    pub fn model_ids(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.model)
            .filter(|model| !model.is_empty())
            .chain(&self.models)
    }

    fn valid(&self) -> bool {
        if self.url.is_empty() {
            return self.model.is_empty() && self.models.is_empty() && self.key.is_empty();
        }
        let Ok(uri) = self.url.parse::<Uri>() else {
            return false;
        };
        let credential_matches = if self.chatgpt() {
            self.key.is_empty() && !self.model.is_empty()
        } else {
            self.owner.is_none() || self.official() && !self.key.is_empty()
        };
        self.name.len() <= 100
            && !self.name.chars().any(char::is_control)
            && self.url.len() <= 2048
            && !self.url.contains(['#', '\\'])
            && uri
                .authority()
                .is_some_and(|a| !a.as_str().contains(['@', '%']) && !a.host().is_empty())
            && uri.query().is_none()
            && (self.kind() != "openai" || !uri.host().is_some_and(provider::confidential))
            && self.owner.as_deref().is_none_or(config::valid_id)
            && credential_matches
            && (uri.scheme_str() == Some("https")
                || uri.scheme_str() == Some("http")
                    && uri.host().is_some_and(|h| LOOPBACK.contains(&h)))
            && self.models.len() < 1000
            && (!self.model.is_empty() || (self.official() && !self.key.is_empty()))
            && self
                .model_ids()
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
            owner: None,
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
        if !endpoint.valid() || (locked && (endpoint.model.is_empty() || endpoint.chatgpt())) {
            return Err("invalid model endpoint, model or key".into());
        }
        if !locked && let Some(data) = store.read(NAME)? {
            endpoint = serde_json::from_slice(&Zeroizing::new(data))?;
            if endpoint.provider != PRIMARY || endpoint.owner.is_some() || !endpoint.valid() {
                return Err("invalid saved model endpoint".into());
            }
        }
        if !locked {
            legacy::activate(store)?;
        }
        let mut endpoints = std::collections::BTreeMap::new();
        endpoints.insert(primary(), Arc::new(endpoint));
        let names = store.db.prepare(
            "SELECT c.name, nullif(p.owner_id,'') FROM credential_records c LEFT JOIN model_catalog p
              ON p.kind='provider' AND c.name='native/additional/'||p.id
              WHERE c.name GLOB 'native/additional/*'",
        )?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
        for (name, owner) in names {
            let provider = &name[EXTRA.len()..];
            if !managed(provider) || provider == PRIMARY {
                return Err("invalid provider id".into());
            }
            let mut item = Endpoint::default();
            item.provider = provider.into();
            if !locked || owner.is_some() {
                let bytes = Zeroizing::new(store.read(&name)?.ok_or("missing endpoint")?);
                item = serde_json::from_slice(&bytes)?;
                if item.provider != provider
                    || item.owner != owner
                    || !item.valid()
                    || item.url.is_empty()
                {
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
            if self.locked && endpoint.provider != PRIMARY && endpoint.owner.is_none() {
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
    pub fn connected(&self, owner: &str) -> bool {
        self.endpoints
            .lock()
            .unwrap()
            .values()
            .any(|e| !e.url.is_empty() && e.visible_to(Some(owner)))
    }
    pub fn provider(&self, provider: &str, owner: Option<&str>) -> Result<Arc<Endpoint>> {
        self.endpoints
            .lock()
            .unwrap()
            .get(provider)
            .filter(|e| !e.url.is_empty() && e.visible_to(owner))
            .cloned()
            .ok_or(INVALID.into())
    }
    pub fn resolve(
        &self,
        provider: &str,
        destination: &str,
        owner: Option<&str>,
    ) -> Result<Arc<Endpoint>> {
        self.provider(provider, owner)
            .ok()
            .filter(|e| e.destination() == destination)
            .ok_or_else(|| "Das ursprüngliche Modell ist nicht verbunden.".into())
    }
    pub fn active(&self, endpoint: &Arc<Endpoint>) -> bool {
        self.endpoints
            .lock()
            .unwrap()
            .get(&endpoint.provider)
            .is_some_and(|current| Arc::ptr_eq(endpoint, current))
    }
    pub fn chatgpt(&self, owner: Option<&str>) -> Result<Option<Arc<Endpoint>>> {
        if self.locked && owner.is_none() {
            return Err(INVALID.into());
        }
        Ok(self
            .endpoints
            .lock()
            .map_err(|_| Error::Internal)?
            .values()
            .find(|e| e.owner.as_deref() == owner && e.chatgpt())
            .cloned())
    }

    pub fn connect_chatgpt(
        &self,
        store: &mut Store,
        owner: Option<&str>,
        previous: Option<&Arc<Endpoint>>,
        credentials: &[u8],
        catalog: &Value,
    ) -> Result<Arc<Endpoint>> {
        let current = self.chatgpt(owner)?;
        if match (&current, previous) {
            (None, None) => false,
            (Some(current), Some(previous)) => !Arc::ptr_eq(current, previous),
            _ => true,
        } {
            return Err("Die Verbindung hat sich geändert. Starte die Anmeldung erneut.".into());
        }
        // All callers already hold the store lock, including the generic editor.
        let mut endpoints = self.endpoints.lock().map_err(|_| Error::Internal)?;
        if current.is_none()
            && endpoints
                .values()
                .filter(|e| e.owner.as_deref() == owner)
                .count()
                >= 64
        {
            return Err(INVALID.into());
        }
        let next = Arc::new(Endpoint {
            provider: match &current {
                Some(e) => e.provider.clone(),
                None => format!("native-{}", id()?),
            },
            owner: owner.map(str::to_owned),
            name: "ChatGPT".into(),
            url: chatgpt::RESPONSES.into(),
            model: text(&catalog[0], "id").into(),
            models: vec![],
            key: String::new(),
        });
        if !next.valid() {
            return Err(INVALID.into());
        }
        let mut catalog = catalog.clone();
        for model in catalog.as_array_mut().ok_or(INVALID)? {
            model["providerId"] = json!(next.provider);
        }
        let name = chatgpt::credential(&next);
        let cipher = store
            .seal_credential(&name, credentials)
            .map_err(|_| Error::Internal)?;
        let serialized = serde_json::to_vec(next.as_ref()).map_err(|_| Error::Internal)?;
        store.with_credential(&format!("{EXTRA}{}", next.provider), Some(&serialized), |db| {
            db.execute("INSERT INTO credential_records VALUES (?,?) ON CONFLICT(name) DO UPDATE SET ciphertext=excluded.ciphertext", params![name,cipher])?;
            models::install(db, &next, "")?;
            models::publish_catalog(db, &next, Some(&catalog))
        }).map_err(|_| Error::Internal)?;
        endpoints.insert(next.provider.clone(), next.clone());
        Ok(next)
    }
    pub fn display(&self, owner: Option<&str>) -> Value {
        let all = self.endpoints.lock().unwrap();
        let locked = self.locked && owner.is_none();
        let show = |e: &Endpoint| {
            json!({"providerId":e.provider,"locked":locked,"url":if locked{""}else{&e.url},"model":e.model,"models":e.models,
            "kind":e.kind(),"official":e.official(),"personal":e.owner.is_some(),"hasKey":!e.key.is_empty(),"chatgpt":e.chatgpt(),"destination":e.destination(),"name":e.provider_name(),"label":e.name})
        };
        let mut root = if owner.is_none() {
            show(&all[PRIMARY])
        } else {
            json!({"create":true,"personal":true})
        };
        root["additional"] = all
            .values()
            .filter(|e| e.provider != PRIMARY && !e.url.is_empty() && e.owner.as_deref() == owner)
            .map(|e| show(e))
            .collect();
        root
    }
    pub fn update(&self, store: &mut Store, owner: Option<&str>, args: &Value) -> Result<Value> {
        if self.locked && owner.is_none() {
            return Err("Der Modellserver wird über die Serverumgebung verwaltet.".into());
        }
        let mut all = self.endpoints.lock().map_err(|_| Error::Internal)?;
        let create = args["create"] == true;
        let provider = if create {
            if all.values().filter(|e| e.owner.as_deref() == owner).count() >= 64
                || args["disconnect"] == true
                || args["providerId"].is_string()
            {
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
            all.get(&provider)
                .filter(|e| e.owner.as_deref() == owner)
                .ok_or(INVALID)?
                .as_ref()
        };
        if !create && args["destination"] != current.destination() {
            return Err("Die Verbindung hat sich geändert. Bitte erneut öffnen.".into());
        }
        if current.chatgpt() && args["disconnect"] != true {
            return Err("Verbinde ChatGPT über die Anbieter-Anmeldung erneut.".into());
        }
        let mut next = Endpoint::default();
        next.provider = provider.clone();
        next.owner = owner.map(str::to_owned);
        let preset = args
            .get("preset")
            .map(|value| {
                let kind = value.as_str().ok_or(INVALID)?;
                provider::profile(kind)
                    .filter(|_| provider::CHAT_PROVIDERS.contains(&kind))
                    .ok_or(INVALID)
            })
            .transpose()?;
        if args["disconnect"] != true {
            if let Some(profile) = preset {
                next.url = format!("{}/chat/completions", profile.endpoint);
                next.name = profile.name.into();
                if next.url == current.url {
                    next.name = current.provider_name().into();
                    next.model.clone_from(&current.model);
                    next.models.clone_from(&current.models);
                }
            } else {
                next.name = text(args, "label").trim().to_owned();
                if provider != PRIMARY && owner.is_none() && next.name.is_empty() {
                    return Err(INVALID.into());
                }
                next.url = text(args, "url").trim().into();
                next.model = text(args, "model").trim().into();
                next.models =
                    serde_json::from_value(args["models"].clone()).map_err(|_| INVALID)?;
            }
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
            if next.url.is_empty()
                || !next.valid()
                || !next.url.ends_with("/chat/completions")
                || (preset.is_some() && next.key.is_empty())
            {
                return Err(INVALID.into());
            }
            let mut unique = std::collections::HashSet::from([next.model.clone()]);
            next.models.retain(|m| unique.insert(m.clone()));
        }
        if !next.url.is_empty()
            && all.values().any(|e| {
                e.provider != provider
                    && e.owner.as_deref() == owner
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
                        if current.chatgpt() {
                            tx.execute(
                                "DELETE FROM credential_records WHERE name=?",
                                [chatgpt::credential(current)],
                            )?;
                        }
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
        let result = if preset.is_some() {
            json!({"id":provider,"kind":next.kind(),"name":next.provider_name()})
        } else {
            json!(true)
        };
        if next.url.is_empty() && provider != PRIMARY {
            all.remove(&provider);
        } else {
            all.insert(provider, Arc::new(next));
        }
        Ok(result)
    }
}
