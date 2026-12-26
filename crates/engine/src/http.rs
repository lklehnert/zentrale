//! Static files for the GPUI shell and its browser adapters.
use std::fs;
use std::path::{Component, Path, PathBuf};

const SHELL: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data: blob:; frame-src 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'self'";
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
    if !matches!(name, "" | "index.html" | "app") {
        return (Missing, asset);
    }
    asset.path = root.join("app/index.html");
    if !file(&root, &asset.path) {
        return (Missing, asset);
    }
    asset.policy = SHELL.into();
    if !host.is_empty()
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-:[]".contains(&c))
    {
        asset.policy = SHELL.replace(
            "connect-src 'self'",
            &format!("connect-src 'self' wss://{host} ws://{host}"),
        );
    }
    asset.cache = "no-cache";
    (Entry, asset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serve_only_the_gpui_entry() {
        let root = std::env::temp_dir().join(format!("zentrale-entry-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("index.html"), "old").unwrap();
        for path in ["/", "/app/", "/index.html", "/graphql"] {
            assert_eq!(route(&root, path, "localhost", "").0, Body::Missing);
        }
        fs::create_dir(root.join("app")).unwrap();
        fs::write(root.join("app/index.html"), "gpui").unwrap();
        for path in ["/", "/app/", "/index.html"] {
            let (out, entry) = route(&root, path, "localhost", "");
            assert_eq!(out, Body::Entry);
            assert!(entry
                .policy
                .contains("connect-src 'self' wss://localhost ws://localhost;"));
            assert!(!entry.policy.contains("ws: wss:"));
            assert_eq!(fs::read_to_string(entry.path).unwrap(), "gpui");
        }
        fs::remove_dir_all(&root).unwrap();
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
    }
}
