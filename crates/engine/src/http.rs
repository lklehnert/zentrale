//! Routing for both web clients and their static bundles. The transport
//! streams the selected representation and performs the existing OIDC login.
use std::fs;
use std::path::{Component, Path, PathBuf};

const SHELL: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; connect-src 'self' ws: wss:; img-src 'self' data: blob:; frame-src 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'self'";
const PDF: &str = "connect-src 'self' blob: data:; frame-ancestors 'self'";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(C)]
pub enum Body {
    Missing,
    Invalid,
    Redirect,
    Entry,
    File,
    Gzip,
    Inflate,
}

#[derive(Default, Debug)]
pub struct Asset {
    pub path: PathBuf,
    pub policy: String,
    pub mime: &'static str,
    pub cache: &'static str,
    pub office: bool,
    pub vary: bool,
}

// Match the decoded URL exactly. Never clean paths before routing. Office
// requests can contain repeated slashes and editors forward a raw suffix.
// Only fixed names leave this function, never borrowed request strings.
pub fn endpoint(method: &str, path: &str, oidc: bool) -> &'static str {
    let Some(relative) = path.strip_prefix('/') else {
        return "missing";
    };
    if relative.contains('\0') {
        return "missing";
    }
    let mut parts = relative.splitn(5, '/');
    let segments = [
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ];
    match (method, segments) {
        ("POST", [Some("graphql"), None, ..]) => "graphql",
        ("GET", [Some("events"), None, ..]) => "events",
        ("GET", [Some("private-chat"), None, ..]) => "private",
        ("GET", [Some("auth"), Some("oidc"), Some(action), None, ..])
            if oidc && matches!(action, "start" | "callback") =>
        {
            if action == "start" {
                "signin"
            } else {
                "callback"
            }
        }
        ("POST", [Some("short-chat-knowledge"), None, ..]) => "upload",
        ("GET" | "POST", [Some("attachments"), Some(agent), Some(file), None, ..])
            if !agent.is_empty() && !file.is_empty() =>
        {
            "attachment"
        }
        (_, [Some("ide"), Some(group), Some(session), Some(_), ..])
            if !group.is_empty() && !session.is_empty() =>
        {
            "editor"
        }
        (_, [Some("preview"), Some(group), Some(session), Some(port), ..])
            if !group.is_empty() && !session.is_empty() && !port.is_empty() =>
        {
            "preview"
        }
        ("GET", [Some("workspace-file"), Some("chat"), Some(id), None, ..])
            if crate::attachments::valid_id(id) =>
        {
            "chat-file"
        }
        ("GET" | "POST", [Some("terminal"), Some("chat"), Some(id), None, ..])
            if crate::attachments::valid_id(id) =>
        {
            "chat-terminal"
        }
        (verb, [Some(name), Some(id), None, ..]) if !id.is_empty() => match (verb, name) {
            ("GET", "short-chat-knowledge") => "document",
            ("GET", "transcript-export") => "export",
            ("GET", "workspace-file") => "file",
            ("GET" | "POST", "workspace-changes") => "changes",
            ("GET" | "POST", "agent-ssh") => "ssh",
            ("GET" | "POST", "terminal") => "terminal",
            ("GET" | "HEAD", "side") => "side",
            ("GET", _) => "browser",
            _ => "missing",
        },
        ("GET", _) => "browser",
        _ => "missing",
    }
}

fn version(s: &str) -> bool {
    s.len() == 20
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn office(host: &str, html: bool) -> Option<String> {
    if host.is_empty()
        || host
            .bytes()
            .any(|b| !b.is_ascii_graphic() || b"'\"*/;,@?#\\".contains(&b))
    {
        return None;
    }
    let origin = format!("http://{host}/office/ https://{host}/office/");
    let (scripts, sandbox) = if html {
        ("'unsafe-inline' 'unsafe-eval'", "; sandbox allow-scripts")
    } else {
        ("'wasm-unsafe-eval'", "")
    };
    Some(format!("default-src 'none'; script-src {origin} {scripts}; connect-src {origin} blob: data:; img-src {origin} blob: data:; style-src {origin} 'unsafe-inline'; font-src {origin} data:; worker-src blob:; frame-ancestors 'self'; base-uri 'none'; form-action 'none'{sandbox}"))
}

fn accepts_gzip(header: &str) -> bool {
    header.split(',').any(|entry| {
        let mut parts = entry.split(';');
        if !parts
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case("gzip")
        {
            return false;
        }
        for option in parts {
            if let Some((key, value)) = option.split_once('=') {
                if !key.trim().eq_ignore_ascii_case("q") {
                    continue;
                }
                return matches!(value.trim().parse::<f32>(), Ok(q) if q > 0. && q <= 1.);
            }
        }
        true
    })
}

fn file(root: &Path, path: &Path) -> bool {
    path.is_file() && matches!(path.canonicalize(), Ok(real) if real.starts_with(root))
}

pub fn route(root: &Path, path: &str, host: &str, encoding: &str) -> (Body, Asset) {
    use Body::*;
    let mut asset = Asset::default();
    let relative = Path::new(path.trim_start_matches('/'));
    if path.contains(['\0', '\\'])
        || relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return (Missing, asset);
    }
    // Normalize repeated slashes (the office editor emits them in font paths).
    let relative: PathBuf = relative.components().collect();
    let name = relative.to_str().unwrap_or("");
    if name == "app/index.html" || (name == "app" && path != "/app/") {
        return (Redirect, asset);
    }
    let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
    // The browser returns cross-site with no application session cookie.
    // The callback contains no account data. Only its same-origin completion
    // POST may consume the grant, bound to the session that began sign-in.
    if name == "oauth/callback" || name.ends_with("/oauth/callback") {
        asset.path = root.join("app/callback.html");
        asset.cache = "no-store";
        asset.policy="default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; frame-ancestors 'self'; form-action 'none'".into();
        return (
            if file(&root, &asset.path) {
                File
            } else {
                Missing
            },
            asset,
        );
    }
    let app = name.starts_with("app/");
    asset.path = root.join(&relative);
    if let Some(suffix) = name.strip_prefix("office/") {
        let policy = match office(host, name.ends_with(".html")) {
            Some(value) => value,
            None => return (Invalid, asset),
        };
        asset.policy = policy;
        asset.office = true;
        asset.cache = "no-cache";
        if version(suffix.split('/').next().unwrap_or("")) {
            asset.cache = "public, max-age=31536000, immutable";
        } else if suffix != "VERSION" {
            if let Ok(current) = fs::read_to_string(root.join("office/VERSION")) {
                if version(&current) {
                    asset.path = root.join("office").join(current).join(suffix);
                }
            }
        }
    } else if app || matches!(name, "manifest.webmanifest" | "pwa-sw.js") {
        asset.cache = "no-cache";
        asset.mime = match name {
            "manifest.webmanifest" => "application/manifest+json",
            "pwa-sw.js" => "text/javascript; charset=utf-8",
            _ => "",
        };
    } else if name.starts_with("pdfjs/") {
        asset.policy = PDF.into();
    }

    let plain = file(&root, &asset.path);
    if app || asset.office {
        let mut compressed = asset.path.as_os_str().to_owned();
        compressed.push(".gz");
        if file(&root, Path::new(&compressed)) {
            asset.vary = true;
            if accepts_gzip(encoding) {
                return (Gzip, asset);
            }
            if !plain {
                return (Inflate, asset);
            }
        }
    }
    if plain && name != "index.html" {
        return (File, asset);
    }
    if app
        || name == "office"
        || asset.office
        || !asset.mime.is_empty()
        || ["pdfjs/", "assets/", "icons/"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
    {
        return (Missing, asset);
    }
    // A combined build opens GPUI. Standalone classic browser tests and
    // old installations can still serve just their original bundle.
    let gpui = name == "app"
        || (matches!(name, "" | "index.html") && file(&root, &root.join("app/index.html")));
    asset.path = root.join(if gpui { "app/index.html" } else { "index.html" });
    if asset.path.exists() && !file(&root, &asset.path) {
        return (Missing, asset);
    }
    asset.policy = SHELL.into();
    asset.cache = "no-cache";
    (Entry, asset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn methods_and_session_boundaries() {
        for (verb, path, expected) in [
            ("GET", "/private-chat", "private"),
            ("GET", "/events", "events"),
            ("HEAD", "/side/a", "side"),
            ("POST", "/side/a", "missing"),
            ("POST", "/attachments/a/b", "attachment"),
            ("POST", "/attachments//b", "missing"),
            ("POST", "/attachments/a/b/c", "missing"),
            ("GET", "/workspace-file/chat/a", "chat-file"),
            ("GET", "/workspace-file/chat/a/b", "browser"),
            ("POST", "/workspace-file/chat/a", "missing"),
            ("POST", "/workspace-file/a", "missing"),
            ("GET", "/ide/a/session/", "editor"),
            ("PATCH", "/ide/a/session/path/to/file", "editor"),
            ("PUT", "/ide//session/path", "missing"),
            ("PUT", "/preview/a//80/", "missing"),
            ("POST", "/preview/a/session/8080/any/path", "preview"),
            ("GET", "/preview/a/session/8080", "preview"),
            ("GET", "/office/path//file", "browser"),
            ("GET", "/oauth/callback", "browser"),
            ("GET", "/auth/oidc/start", "signin"),
            ("GET", "/auth/oidc/callback", "callback"),
            ("POST", "/graphql", "graphql"),
            ("POST", "/graphql/", "missing"),
        ] {
            assert_eq!(endpoint(verb, path, true), expected, "{verb} {path}");
        }
        assert_eq!(endpoint("GET", "/auth/oidc/start", false), "browser");
    }

    #[test]
    fn encoding_quality_and_office_origin_are_checked() {
        assert!(accepts_gzip("br, GZIP;q=0.5"));
        for value in ["gzip;q=0", "gzip; q = 0", "gzip;q=nan", "br", "gzip;q=2"] {
            assert!(!accepts_gzip(value));
        }
        assert!(office("example.test:8080", true)
            .unwrap()
            .ends_with("sandbox allow-scripts"));
        assert!(office("other.example;\r\nHeader", false).is_none());
    }

    #[test]
    fn unknown_assets_never_fall_back_to_html() {
        for path in [
            "/app/missing.js",
            "/app/../secret",
            "/office/../index.html",
            "/icons/missing",
            "/assets/missing",
            "/app/\0foo",
        ] {
            assert_eq!(
                route(Path::new("."), path, "localhost", "").0,
                Body::Missing
            );
        }
        assert_eq!(
            route(Path::new("."), "/app/", "localhost", "").0,
            Body::Entry
        );
    }
}
