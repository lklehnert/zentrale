//! Browser-bound authorization code flow. The provider client verifies
//! discovery, signatures and claims. No password route exists in SSO mode.
use super::*;
use axum::extract::Query;
use openidconnect::{
    AccessTokenHash, AuthType, AuthorizationCode, ClientId, ClientSecret, CsrfToken,
    EndpointMaybeSet, EndpointNotSet, EndpointSet, HttpRequest, HttpResponse, IssuerUrl,
    JwsSigningAlgorithm, Nonce, OAuth2TokenResponse, PkceCodeChallenge, PkceCodeVerifier,
    RedirectUrl, Scope, TokenResponse,
    core::{CoreAuthenticationFlow, CoreClient, CoreClientAuthMethod, CoreProviderMetadata},
    url::Url,
};
use std::io::{self, Write};
use std::net::IpAddr;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Instant;

pub const CALLBACK: &str = "/auth/oidc/callback";
const TTL: Duration = Duration::from_secs(300);
const DENIED: Error = Error::Invalid("OpenID Connect-Anmeldung fehlgeschlagen.");
type Client = CoreClient<
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

struct Flow {
    at: Instant,
    client: Arc<Client>,
    nonce: Nonce,
    verifier: PkceCodeVerifier,
}

pub struct Provider {
    issuer: IssuerUrl,
    client_id: ClientId,
    secret: ClientSecret,
    redirect: RedirectUrl,
    direct: bool,
    address: Option<IpAddr>,
    ca_file: Option<PathBuf>,
    cache: Mutex<Option<(Instant, Arc<Client>)>>,
    pending: Mutex<HashMap<String, Flow>>,
}

pub struct Identity {
    pub subject: String,
    pub username: String,
    pub name: String,
}

fn valid(url: &Url, local: bool) -> bool {
    url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && (url.scheme() == "https"
            || local
                && url.scheme() == "http"
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
}

impl Provider {
    pub fn issuer(&self) -> &str {
        self.issuer.as_str()
    }

    pub fn configured(origin: &str) -> database::Result<Option<Self>> {
        let get = |name: &str| env::var(format!("ZENTRALE_OIDC_{name}")).unwrap_or_default();
        let direct = match get("DIRECT").as_str() {
            "" | "false" | "0" => false,
            "true" | "1" => true,
            _ => return Err("invalid ZENTRALE_OIDC_DIRECT".into()),
        };
        let (issuer, client, secret, redirect) = (
            get("ISSUER"),
            get("CLIENT_ID"),
            get("CLIENT_SECRET"),
            get("REDIRECT_URL"),
        );
        let fields = [&issuer, &client, &secret, &redirect];
        if !direct && fields.iter().all(|s| s.is_empty()) {
            return Ok(None);
        }
        if fields
            .iter()
            .any(|s| s.trim().is_empty() || s.len() > 4096 || s.chars().any(char::is_control))
            || redirect != format!("{origin}{CALLBACK}")
        {
            return Err("incomplete OIDC configuration or unexpected callback URL".into());
        }
        let issuer = IssuerUrl::new(issuer)?;
        if !valid(issuer.url(), !direct) || issuer.url().query().is_some() {
            return Err("invalid OIDC issuer".into());
        }
        let address = match get("ADDRESS").as_str() {
            "" => None,
            ip => Some(ip.parse().map_err(|_| "invalid ZENTRALE_OIDC_ADDRESS")?),
        };
        let ca_file = match get("CA_FILE").as_str() {
            "" => None,
            path => {
                let path = PathBuf::from(path);
                if !path.is_absolute() || !path.is_file() {
                    return Err("invalid ZENTRALE_OIDC_CA_FILE".into());
                }
                Some(path)
            }
        };
        Ok(Some(Self {
            issuer,
            client_id: ClientId::new(client),
            secret: ClientSecret::new(secret),
            redirect: RedirectUrl::new(redirect)?,
            direct,
            address,
            ca_file,
            cache: Mutex::default(),
            pending: Mutex::default(),
        }))
    }

    // Ordinary traffic uses the host route. The optional direct route is
    // limited to the configured HTTPS issuer and cannot follow redirects.
    fn request(&self, req: HttpRequest) -> io::Result<HttpResponse> {
        let bad = || io::Error::other("OIDC endpoint unavailable");
        let uri = req.uri().to_string();
        let url = Url::parse(&uri).map_err(|_| bad())?;
        if !valid(&url, self.issuer.url().scheme() == "http")
            || ((self.direct || self.address.is_some())
                && url.origin() != self.issuer.url().origin())
        {
            return Err(bad());
        }
        let mut cmd = Command::new("curl");
        cmd.env_clear().args([
            "-q",
            "--silent",
            "--fail",
            "--globoff",
            "--proto",
            "=https,http",
            "--max-time",
            "10",
            "--max-filesize",
            "1048576",
            "--write-out",
            "\n%{http_code}\n%{content_type}",
            "--url",
            &uri,
        ]);
        if self.direct {
            cmd.args(["--interface", "if!eth0"]);
        }
        if let Some(address) = self.address {
            let address = match address {
                IpAddr::V4(ip) => ip.to_string(),
                IpAddr::V6(ip) => format!("[{ip}]"),
            };
            let host = url.host_str().ok_or_else(bad)?;
            let port = url.port_or_known_default().ok_or_else(bad)?;
            cmd.arg("--resolve").arg(format!("{host}:{port}:{address}"));
        }
        if let Some(ca_file) = &self.ca_file {
            cmd.arg("--cacert").arg(ca_file);
        }
        let mut options = Zeroizing::new(String::new());
        for (k, v) in req.headers() {
            let v = v.to_str().map_err(|_| bad())?;
            options.push_str(&format!("header = {}\n", json!(format!("{k}: {v}"))));
        }
        if req.method() == axum::http::Method::POST {
            let data = std::str::from_utf8(req.body()).map_err(|_| bad())?;
            options.push_str(&format!("data-binary = {}\n", json!(data)));
        } else if req.method() != axum::http::Method::GET {
            return Err(bad());
        }
        let mut child = cmd
            .args(["--config", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let sent = child.stdin.take().unwrap().write_all(options.as_bytes());
        let mut buf = Vec::new();
        let read = child
            .stdout
            .take()
            .unwrap()
            .take(1050000)
            .read_to_end(&mut buf);
        let status = child.wait()?;
        sent?;
        read?;
        if !status.success() || buf.len() >= 1050000 {
            return Err(bad());
        }
        let mut parts = buf.rsplitn(3, |b| *b == b'\n');
        let mime = parts.next().ok_or_else(bad)?;
        if parts.next() != Some(b"200".as_slice()) {
            return Err(bad());
        }
        let body = parts.next().ok_or_else(bad)?;
        let mut response = HttpResponse::new(body.to_vec());
        response.headers_mut().insert(
            h::CONTENT_TYPE,
            axum::http::HeaderValue::from_bytes(mime).map_err(|_| bad())?,
        );
        Ok(response)
    }

    fn discover(&self) -> Result<Arc<Client>> {
        let mut cache = self.cache.lock().map_err(|_| Error::Internal)?;
        if let Some((at, client)) = cache.as_ref()
            && at.elapsed() < TTL
        {
            return Ok(client.clone());
        }
        let metadata = CoreProviderMetadata::discover(&self.issuer, &|r| self.request(r))
            .map_err(|_| DENIED)?;
        if metadata.issuer().as_str() != self.issuer()
            || !valid(
                metadata.authorization_endpoint().url(),
                self.issuer.url().scheme() == "http",
            )
            || metadata.token_endpoint().is_none()
        {
            return Err(DENIED);
        }
        let auth = match metadata.token_endpoint_auth_methods_supported() {
            Some(methods) if !methods.contains(&CoreClientAuthMethod::ClientSecretBasic) => {
                if !methods.contains(&CoreClientAuthMethod::ClientSecretPost) {
                    return Err(DENIED);
                }
                AuthType::RequestBody
            }
            _ => AuthType::BasicAuth,
        };
        let client = Arc::new(
            CoreClient::from_provider_metadata(
                metadata,
                self.client_id.clone(),
                Some(self.secret.clone()),
            )
            .set_auth_type(auth)
            .set_redirect_uri(self.redirect.clone()),
        );
        *cache = Some((Instant::now(), client.clone()));
        Ok(client)
    }

    fn cookie_name(&self) -> &'static str {
        if self.redirect.url().scheme() == "https" {
            "__Host-zentrale-oidc-flow"
        } else {
            "zentrale-oidc-flow"
        }
    }
    fn cookie(&self, token: &str) -> String {
        let secure = if self.redirect.url().scheme() == "https" {
            "; Secure"
        } else {
            ""
        };
        let age = if token.is_empty() { 0 } else { TTL.as_secs() };
        format!(
            "{}={token}; Max-Age={age}; Path=/; HttpOnly; SameSite=Lax{secure}",
            self.cookie_name()
        )
    }

    fn begin(&self) -> Result<Response> {
        let client = self.discover()?;
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state, nonce) = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scope(Scope::new("profile".into()))
            .set_pkce_challenge(challenge)
            .url();
        let token = id()?;
        let mut pending = self.pending.lock().map_err(|_| Error::Internal)?;
        pending.retain(|_, f| f.at.elapsed() < TTL);
        if pending.len() >= 1024 {
            return Err(DENIED);
        }
        pending.insert(
            binding(state.secret(), &token),
            Flow {
                at: Instant::now(),
                client,
                nonce,
                verifier,
            },
        );
        Ok((
            [(h::SET_COOKIE, self.cookie(&token))],
            Redirect::to(url.as_str()),
        )
            .into_response())
    }
    fn finish(&self, headers: &HeaderMap, callback: Callback) -> Result<Identity> {
        let prefix = format!("{}=", self.cookie_name());
        let mut cookies = headers
            .get_all(h::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|s| s.trim().strip_prefix(&prefix));
        let browser = cookies.next().ok_or(DENIED)?;
        if cookies.next().is_some() || browser.len() != 32 || callback.state.len() > 256 {
            return Err(DENIED);
        }
        let flow = self
            .pending
            .lock()
            .map_err(|_| Error::Internal)?
            .remove(&binding(&callback.state, browser))
            .ok_or(DENIED)?;
        if flow.at.elapsed() >= TTL
            || callback.error.is_some()
            || callback.iss.is_some_and(|s| s != self.issuer())
        {
            return Err(DENIED);
        }
        let code = callback
            .code
            .filter(|s| !s.is_empty() && s.len() <= 8192)
            .ok_or(DENIED)?;
        let response = flow
            .client
            .exchange_code(AuthorizationCode::new(code))
            .map_err(|_| DENIED)?
            .set_pkce_verifier(flow.verifier)
            .request(&|r| self.request(r))
            .map_err(|_| DENIED)?;
        let token = response.id_token().ok_or(DENIED)?;
        let verifier = flow.client.id_token_verifier();
        let alg = token.signing_alg().map_err(|_| DENIED)?;
        if alg.uses_shared_secret() || alg.key_type().is_none() {
            return Err(DENIED);
        }
        let claims = token.claims(&verifier, &flow.nonce).map_err(|_| DENIED)?;
        if let Some(expected) = claims.access_token_hash() {
            let key = token.signing_key(&verifier).map_err(|_| DENIED)?;
            let bound = AccessTokenHash::from_token(response.access_token(), alg, key)
                .map_err(|_| DENIED)?;
            if &bound != expected {
                return Err(DENIED);
            }
        }
        let subject = claims.subject().as_str();
        if claims.issuer().as_str() != self.issuer()
            || claims.audiences().len() != 1
            || claims
                .authorized_party()
                .is_some_and(|v| v != &self.client_id)
            || claims.issue_time().timestamp() > now() + 300
            || subject.len() > 255
            || subject.trim().is_empty()
            || !subject.bytes().all(|b| (32..127).contains(&b))
        {
            return Err(DENIED);
        }
        Ok(Identity {
            subject: subject.into(),
            username: claims
                .preferred_username()
                .map(|n| n.to_string())
                .unwrap_or_default(),
            name: claims
                .name()
                .and_then(|v| v.get(None))
                .map(|n| n.to_string())
                .unwrap_or_default(),
        })
    }
}
fn binding(state: &str, browser: &str) -> String {
    accounts::digest(&format!("{state}/{browser}"))
}

#[derive(Deserialize)]
pub struct Callback {
    state: String,
    code: Option<String>,
    iss: Option<String>,
    error: Option<String>,
}

fn result(reply: Result<Response>) -> Response {
    let response = reply
        .unwrap_or_else(|_| (Status::UNAUTHORIZED, "OpenID Connect login failed.").into_response());
    (
        [
            (h::CACHE_CONTROL, "no-store"),
            (h::REFERRER_POLICY, "no-referrer"),
        ],
        response,
    )
        .into_response()
}

pub async fn start(State(app): State<App>) -> Response {
    result(blocking(move || app.oidc.as_ref().ok_or(DENIED)?.begin()).await)
}

pub async fn callback(
    State(app): State<App>,
    headers: HeaderMap,
    params: std::result::Result<Query<Callback>, axum::extract::rejection::QueryRejection>,
) -> Response {
    result(
        blocking(move || {
            let Query(query) = params.map_err(|_| DENIED)?;
            let provider = app.oidc.as_ref().ok_or(DENIED)?;
            let identity = provider.finish(&headers, query)?;
            let cookie = app.sign_in(identity)?;
            let mut response = Redirect::to("/").into_response();
            for value in [provider.cookie(""), cookie] {
                response
                    .headers_mut()
                    .append(h::SET_COOKIE, value.parse().map_err(|_| Error::Internal)?);
            }
            Ok(response)
        })
        .await,
    )
}
