//! Read public pages on the chat's network route without allocating a worker.
use crate::{App, Error, Network, Result, endpoint};
use encoding_rs::{Encoding, UTF_8};
use html5ever::{ParseOpts, parse_document, tendril::TendrilSink, tree_builder::TreeBuilderOpts};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, io::ErrorKind, process::Stdio, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

pub(super) const TOOL: &str = "web_fetch";
pub(super) const MAX_URL: usize = 4096;
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_HEADERS: usize = 64 * 1024;
const MAX_TEXT: usize = 32 * 1024;
const UNAVAILABLE: &str = "Die Webseite ist über die gewählte Verbindung nicht erreichbar.";
const BLOCKED: &str = "Webseitenabruf ist nur für öffentliche HTTP- und HTTPS-Adressen möglich.";
const TOO_MANY_REDIRECTS: &str = "Die Webseite leitet zu oft weiter.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fetch {
    url: String,
}

impl Fetch {
    pub(super) fn parse(raw: &str) -> Option<Self> {
        let call: Self = serde_json::from_str(raw).ok()?;
        (call.url.len() <= MAX_URL && !call.url.trim().is_empty()).then_some(call)
    }

    pub(super) fn display_url(&self) -> Option<String> {
        target(&self.url, None).ok().map(|url| display_url(&url))
    }
}

fn target(raw: &str, base: Option<&Url>) -> Result<Url> {
    if raw.len() > MAX_URL || raw.chars().any(|c| c.is_control() || c == '\\') {
        return Err(BLOCKED.into());
    }
    let mut url = Url::options()
        .base_url(base)
        .parse(raw)
        .map_err(|_| Error::Invalid(BLOCKED))?;
    if !matches!(url.scheme(), "http" | "https")
        || base.is_some_and(|from| from.scheme() == "https" && url.scheme() != "https")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(BLOCKED.into());
    }
    // URL canonicalizes IP literals and IDNs before this hostname check.
    let domain = url.domain().ok_or(Error::Invalid(BLOCKED))?;
    let host = domain.strip_suffix('.').unwrap_or(domain);
    let (_, tld) = host.rsplit_once('.').ok_or(Error::Invalid(BLOCKED))?;
    if host.len() > 253
        || matches!(
            tld,
            "alt"
                | "arpa"
                | "corp"
                | "example"
                | "exit"
                | "home"
                | "internal"
                | "invalid"
                | "lan"
                | "local"
                | "localdomain"
                | "localhost"
                | "onion"
                | "test"
        )
        || host.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return Err(BLOCKED.into());
    }
    if domain != host {
        let canonical = host.to_owned();
        url.set_host(Some(&canonical))
            .map_err(|_| Error::Invalid(BLOCKED))?;
    }
    url.set_fragment(None);
    if url.as_str().len() > MAX_URL {
        return Err(BLOCKED.into());
    }
    Ok(url)
}

fn display_url(url: &Url) -> String {
    let mut url = url.clone();
    url.set_query(None);
    url.to_string()
}

#[derive(Serialize)]
pub(crate) struct Page {
    pub url: String,
    pub title: String,
    pub content: String,
    pub truncated: bool,
}

pub(crate) enum Failure {
    Request(Error),
    Http(u16),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Request(error)
    }
}

impl Failure {
    pub fn message(&self) -> Cow<'static, str> {
        match self {
            Self::Request(error) => Cow::Borrowed(error.message()),
            Self::Http(code) => {
                Cow::Owned(format!("Die Webseite hat mit HTTP {code} geantwortet."))
            }
        }
    }
}

pub(crate) async fn execute(
    app: &App,
    network: Network,
    call: &Fetch,
) -> std::result::Result<Page, Failure> {
    let limit = if network == Network::Tor { 120 } else { 30 };
    tokio::time::timeout(Duration::from_secs(limit), fetch(app, network, &call.url))
        .await
        .map_err(|_| Error::Invalid("Der Webseitenabruf hat zu lange gedauert."))?
}

async fn fetch(app: &App, network: Network, input: &str) -> std::result::Result<Page, Failure> {
    let mut url = target(input, None)?;
    for _ in 0..=4 {
        let (raw, truncated) = download(app, network, &url).await?;
        let response = response(&raw)?;
        if matches!(response.status, 301 | 302 | 303 | 307 | 308) {
            url = target(
                response
                    .header("Location")
                    .ok_or(Error::Invalid(UNAVAILABLE))?,
                Some(&url),
            )?;
            continue;
        }
        if !(200..300).contains(&response.status) {
            return Err(Failure::Http(response.status));
        }
        let (title, content, shortened) = readable(response.header("Content-Type"), response.body)?;
        return Ok(Page {
            url: url.into(),
            title,
            content,
            truncated: shortened || truncated,
        });
    }
    Err(Error::Invalid(TOO_MANY_REDIRECTS).into())
}

async fn download(app: &App, network: Network, url: &Url) -> Result<(Vec<u8>, bool)> {
    let mut cmd = endpoint::curl(None).map_err(|_| Error::Invalid(UNAVAILABLE))?;
    cmd.args([
        "--no-fail",
        "--include",
        "--suppress-connect-headers",
        "--compressed",
        "--config",
        "-",
    ])
    .stdin(Stdio::piped());
    let _route = app
        .turns
        .routes
        .bind_public_web(
            network,
            &mut cmd,
            url.host_str().unwrap(),
            url.port_or_known_default().unwrap(),
        )
        .await
        .map_err(|err| {
            if err.kind() == ErrorKind::PermissionDenied {
                Error::Invalid(BLOCKED)
            } else {
                Error::Invalid(UNAVAILABLE)
            }
        })?;
    let mut child = cmd.spawn().map_err(|_| Error::Invalid(UNAVAILABLE))?;
    // The URL may include a query string. Pass it over stdin instead of argv.
    let config = format!("url = \"{}\"\n", url.as_str().replace('"', "\\\""));
    child
        .stdin
        .take()
        .ok_or(Error::Internal)?
        .write_all(config.as_bytes())
        .await
        .map_err(|_| Error::Invalid(UNAVAILABLE))?;
    let mut buffer = Vec::new();
    child
        .stdout
        .take()
        .ok_or(Error::Internal)?
        .take((MAX_RESPONSE + 1) as u64)
        .read_to_end(&mut buffer)
        .await
        .map_err(|_| Error::Invalid(UNAVAILABLE))?;
    let truncated = buffer.len() > MAX_RESPONSE;
    if truncated {
        buffer.truncate(MAX_RESPONSE);
        // The child's bounded stdout was closed. Dropping the child cancels the transfer.
    } else if !child
        .wait()
        .await
        .map_err(|_| Error::Invalid(UNAVAILABLE))?
        .success()
    {
        return Err(UNAVAILABLE.into());
    }
    Ok((buffer, truncated))
}

struct Response<'a> {
    status: u16,
    headers: &'a str,
    body: &'a [u8],
}

impl<'a> Response<'a> {
    fn header(&self, name: &str) -> Option<&'a str> {
        self.headers.lines().skip(1).find_map(|line| {
            let (field, value) = line.split_once(':')?;
            field.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

fn response(mut bytes: &[u8]) -> Result<Response<'_>> {
    let mut remaining = MAX_HEADERS;
    loop {
        let end = bytes[..bytes.len().min(remaining)]
            .windows(4)
            .position(|sep| sep == b"\r\n\r\n")
            .ok_or(Error::Invalid(UNAVAILABLE))?;
        let headers =
            std::str::from_utf8(&bytes[..end]).map_err(|_| Error::Invalid(UNAVAILABLE))?;
        let mut status_line = headers
            .lines()
            .next()
            .unwrap_or_default()
            .split_ascii_whitespace();
        let status: u16 = status_line
            .next()
            .filter(|v| v.starts_with("HTTP/"))
            .and_then(|_| status_line.next()?.parse().ok())
            .ok_or(Error::Invalid(UNAVAILABLE))?;
        bytes = &bytes[end + 4..];
        remaining -= end + 4;
        if !(100..200).contains(&status) {
            return Ok(Response {
                status,
                headers,
                body: bytes,
            });
        }
    }
}

fn readable(content_type: Option<&str>, body: &[u8]) -> Result<(String, String, bool)> {
    let mut mime = content_type.unwrap_or_default().split(';').map(str::trim);
    let kind = mime.next().unwrap_or_default().to_ascii_lowercase();
    let charset = mime.find_map(|parameter| {
        let (key, value) = parameter.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| value.trim().trim_matches('"'))
    });
    let encoding = charset
        .and_then(|name| Encoding::for_label(name.as_bytes()))
        .unwrap_or(UTF_8);
    let (decoded, _, _) = encoding.decode(body);
    let (title, mut content) = match kind.as_str() {
        "text/html" | "application/xhtml+xml" => html(&decoded),
        "text/plain" | "text/markdown" | "application/json" => {
            (String::new(), decoded.trim().to_owned())
        }
        _ => return Err("Die Webseite liefert kein unterstütztes Textformat.".into()),
    };
    if content.is_empty() {
        return Err("Die Webseite enthält keinen lesbaren Text.".into());
    }
    let truncated = content.len() > MAX_TEXT;
    content.truncate(content.floor_char_boundary(MAX_TEXT.min(content.len())));
    if truncated {
        content.truncate(content.trim_end().len());
    }
    Ok((title, content, truncated))
}

fn html(source: &str) -> (String, String) {
    let options = ParseOpts {
        tree_builder: TreeBuilderOpts {
            scripting_enabled: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let document = parse_document(RcDom::default(), options).one(source);
    let mut pending = vec![document.document.clone()];
    let (mut title, mut body, mut main, mut article) = (None, None, None, None);
    while let Some(node) = pending.pop() {
        if let NodeData::Element { name, .. } = &node.data {
            match name.local.as_ref() {
                "title" => {
                    title.get_or_insert_with(|| node.clone());
                }
                "body" => {
                    body.get_or_insert_with(|| node.clone());
                }
                "main" => {
                    main.get_or_insert_with(|| node.clone());
                }
                "article" => {
                    article.get_or_insert_with(|| node.clone());
                }
                "aside" | "footer" | "nav" | "script" | "style" | "svg" | "template" => continue,
                _ => (),
            }
        }
        pending.extend(node.children.borrow().iter().rev().cloned());
    }
    let mut title = title.map_or_else(String::new, visible_text);
    title.truncate(title.floor_char_boundary(240.min(title.len())));
    let preferred = main
        .or(article)
        .map(visible_text)
        .filter(|text| !text.is_empty());
    (
        title,
        preferred.unwrap_or_else(|| body.map_or_else(String::new, visible_text)),
    )
}

fn visible_text(root: Handle) -> String {
    let mut pending = vec![(root, false)];
    let mut output = String::new();
    let mut space = false;
    while let Some((node, closing)) = pending.pop() {
        match &node.data {
            NodeData::Element { name, attrs, .. } => {
                let tag = name.local.as_ref();
                if matches!(
                    tag,
                    "aside"
                        | "button"
                        | "footer"
                        | "form"
                        | "iframe"
                        | "nav"
                        | "noscript"
                        | "script"
                        | "style"
                        | "svg"
                        | "template"
                ) || attrs
                    .borrow()
                    .iter()
                    .any(|attr| attr.name.local.as_ref() == "hidden")
                {
                    continue;
                }
                if matches!(
                    tag,
                    "article"
                        | "blockquote"
                        | "br"
                        | "div"
                        | "dl"
                        | "dt"
                        | "dd"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "h5"
                        | "h6"
                        | "hr"
                        | "li"
                        | "main"
                        | "p"
                        | "pre"
                        | "section"
                        | "tr"
                ) {
                    if !output.is_empty() && !output.ends_with('\n') {
                        output.push('\n');
                    }
                    space = false;
                    if !closing {
                        pending.push((node.clone(), true));
                    }
                } else if closing && matches!(tag, "td" | "th") {
                    space = true;
                } else if matches!(tag, "td" | "th") {
                    pending.push((node.clone(), true));
                }
            }
            NodeData::Text { contents } => {
                for c in contents.borrow().chars() {
                    if c.is_whitespace() {
                        space = true;
                    } else if !c.is_control() {
                        if space && !output.is_empty() && !output.ends_with('\n') {
                            output.push(' ');
                        }
                        output.push(c);
                        space = false;
                    }
                }
            }
            _ => (),
        }
        if !closing {
            pending.extend(
                node.children
                    .borrow()
                    .iter()
                    .rev()
                    .map(|child| (child.clone(), false)),
            );
        }
        if output.len() > MAX_TEXT {
            break;
        }
    }
    output.truncate(output.trim_end().len());
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricts_redirects_and_preserves_a_public_url() {
        let url = target("https://Example.COM./docs/one?source=example#part", None).unwrap();
        assert_eq!(url.as_str(), "https://example.com/docs/one?source=example");
        assert_eq!(display_url(&url), "https://example.com/docs/one");
        assert_eq!(
            target("../two", Some(&url)).unwrap().as_str(),
            "https://example.com/two"
        );
        for location in [
            "https://localhost/",
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://example.internal/",
            "https://example.com:8443/",
            "https://name:secret@example.com/",
            "http://example.com/",
            "file:///example",
            "//host.exit/",
        ] {
            assert!(target(location, Some(&url)).is_err(), "{location}");
        }
    }

    #[test]
    fn extracts_the_document_and_bounds_the_model_output() {
        let body = b"HTTP/2 103\r\nLink: <unused>\r\n\r\nHTTP/2 200\r\ncOnTeNt-TyPe: text/html; charset=windows-1252\r\n\r\n<title>Test &amp; Text</title><nav>ignored</nav><main><h1>Gr\xfc\xdfe</h1><p>Erster <strong>Satz</strong>.</p><script>hidden</script><div hidden>extra</div></main>";
        let page = response(body).unwrap();
        assert_eq!(page.status, 200);
        let (title, text, shortened) = readable(page.header("content-type"), page.body).unwrap();
        assert_eq!(title, "Test & Text");
        assert_eq!(text, "Grüße\nErster Satz.");
        assert!(!shortened);
        assert!(readable(Some("application/pdf"), b"%PDF").is_err());
        let (_, text, shortened) =
            readable(Some("text/plain"), "🐱".repeat(MAX_TEXT).as_bytes()).unwrap();
        assert_eq!(text.len(), MAX_TEXT);
        assert!(shortened);
    }
}
