//! Server and UI provider capabilities. Credentials never enter the catalog.

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Transport {
    Direct,
    Chat,
    Encrypted,
}
use Transport::*;

pub struct Profile {
    pub id: &'static str,
    pub name: &'static str,
    pub endpoint: &'static str,
    pub login: Option<&'static str>,
    pub transport: Transport,
}

impl Profile {
    const fn new(id: &'static str, name: &'static str, endpoint: &'static str) -> Self {
        Self {
            id,
            name,
            endpoint,
            login: None,
            transport: Direct,
        }
    }
    const fn login(self, method: &'static str) -> Self {
        Self {
            login: Some(method),
            ..self
        }
    }
    const fn via(self, transport: Transport) -> Self {
        Self { transport, ..self }
    }
    pub fn methods(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once("api").chain(self.login)
    }
}

pub const DEVICE_ENDPOINT: &str = "https://chatgpt.com/backend-api/codex";
pub const PROFILES: &[Profile] = &[
    Profile::new("openai", "OpenAI", "https://api.openai.com/v1").login("device"),
    Profile::new("anthropic", "Anthropic", "https://api.anthropic.com/v1"),
    Profile::new("openrouter", "OpenRouter", "https://openrouter.ai/api/v1").login("browser"),
    Profile::new(
        "commandcode",
        "Command Code MOAT",
        "https://api.commandcode.ai/inference/v1",
    ),
    Profile::new(
        "featherless",
        "Featherless",
        "https://api.featherless.ai/v1",
    ),
    Profile::new("redpill", "RedPill", "https://api.redpill.ai/v1").via(Encrypted),
    Profile::new("lebrel", "Lebrel", "https://api.lebrel.ai/v1").via(Encrypted),
    Profile::new(
        "computecheap",
        "Compute Cheap",
        "https://inference.compute.cheap/v1",
    )
    .via(Chat),
    Profile::new("venice", "Venice", "https://api.venice.ai/api/v1").via(Chat),
    Profile::new("chutes", "Chutes", "https://llm.chutes.ai/v1").via(Chat),
    Profile::new("tinfoil", "Tinfoil", "https://inference.tinfoil.sh/v1").via(Encrypted),
    Profile::new("nearai", "NEAR AI", "https://cloud-api.near.ai/v1").via(Encrypted),
    Profile::new(
        "privatemode",
        "Privatemode",
        "https://api.privatemode.ai/v1",
    )
    .via(Encrypted),
    Profile::new("modal", "Modal", ""),
    Profile::new("replicate", "Replicate", "https://api.replicate.com/v1"),
    Profile::new("fal", "fal.ai", "https://fal.run"),
    Profile::new("opencode", "OpenCode", "https://opencode.ai/zen/v1"),
    Profile::new("mistral", "Mistral", "https://api.mistral.ai/v1"),
    Profile::new("litellm", "LiteLLM", ""),
    Profile::new(
        "gemini",
        "Google / Gemini",
        "https://generativelanguage.googleapis.com/v1beta",
    )
    .login("oauth"),
];

pub fn profile(id: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.id == id)
}

pub const CHAT_PROVIDERS: &[&str] = &[
    "openai",
    "openrouter",
    "redpill",
    "nearai",
    "privatemode",
    "tinfoil",
    "venice",
    "chutes",
];

pub fn chat_kind(base: &str) -> &'static str {
    PROFILES
        .iter()
        .find(|p| CHAT_PROVIDERS.contains(&p.id) && p.endpoint == base)
        .map_or("openai", |p| p.id)
}

pub fn venice_encrypted(model: &str) -> bool {
    model
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("e2ee-"))
}

pub fn verified(kind: &str, model: &str) -> Option<&'static str> {
    match kind {
        "redpill" => Some("redpill"),
        "nearai" => Some("nearai"),
        "privatemode" => Some("privatemode"),
        "tinfoil" => Some("tinfoil"),
        "venice" if venice_encrypted(model) => Some("venice"),
        _ => None,
    }
}

pub fn hosted(kind: &str) -> bool {
    matches!(kind, "modal" | "replicate" | "fal")
}

pub fn confidential(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    host.eq_ignore_ascii_case("attested.lebrel.ai")
        || PROFILES
            .iter()
            .filter(|p| p.transport == Encrypted || p.id == "venice")
            .any(|p| {
                p.endpoint
                    .strip_prefix("https://")
                    .and_then(|s| s.split('/').next())
                    .is_some_and(|h| h.eq_ignore_ascii_case(host))
            })
}

pub struct Settings<'a> {
    pub kind: &'a str,
    pub auth: &'a str,
    pub billing: &'a str,
    pub transport: &'a str,
    pub url: &'a str,
    pub client: &'a str,
    pub project: &'a str,
    pub has_tokens: bool,
}

#[derive(Debug)]
pub struct Defaults {
    pub auth: &'static str,
    pub billing: &'static str,
    pub url: &'static str,
}

pub fn defaults(s: &Settings<'_>) -> Result<Defaults, &'static str> {
    if !matches!(s.transport, "" | "auto" | "http" | "websocket") {
        return Err("responses transport must be auto, http or websocket");
    }
    let p = profile(s.kind).ok_or("unsupported provider")?;
    let auth = p
        .methods()
        .find(|a| *a == s.auth || s.auth.is_empty())
        .ok_or("unsupported provider authentication method")?;
    let url = if auth == "device" {
        DEVICE_ENDPOINT
    } else {
        p.endpoint
    };
    let other = !s.url.is_empty() && s.url != url;
    if p.transport != Direct && (other || s.transport == "websocket" || s.has_tokens) {
        return Err("this provider requires its official endpoint and API key");
    }
    let billing = match s.billing {
        "" if auth == "device" => "fixed",
        "" | "metered" => "metered",
        "fixed" => "fixed",
        _ => return Err("billing mode must be metered or fixed"),
    };
    if auth == "oauth" {
        if other {
            return Err("Google OAuth only supports the official Gemini API endpoint");
        }
        if billing != "metered" {
            return Err("Google API OAuth uses metered API billing, not a consumer subscription");
        }
        if [s.client, s.project]
            .iter()
            .any(|v| v.is_empty() || v.contains(['\r', '\n', '\0']))
        {
            return Err("Google OAuth client ID and API project are required");
        }
    }
    Ok(Defaults { auth, url, billing })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_is_consistent() {
        let mut ids = std::collections::HashSet::new();
        for p in PROFILES {
            assert!(ids.insert(p.id));
            for auth in p.methods() {
                let s = Settings {
                    kind: p.id,
                    auth,
                    billing: "",
                    url: "",
                    transport: "",
                    client: "test",
                    project: "test",
                    has_tokens: false,
                };
                let d = defaults(&s).unwrap();
                assert_eq!(d.auth, auth);
                assert_eq!(d.billing == "fixed", auth == "device");
                if p.transport == Encrypted {
                    let host = d
                        .url
                        .strip_prefix("https://")
                        .unwrap()
                        .split('/')
                        .next()
                        .unwrap();
                    assert!(confidential(&format!("{}.", host.to_ascii_uppercase())));
                    assert!(defaults(&Settings {
                        url: "https://other.invalid",
                        ..s
                    })
                    .is_err());
                }
            }
        }
        assert!(!confidential("api.redpill.ai.example"));
        assert!(confidential("attested.lebrel.ai"));
    }
}
