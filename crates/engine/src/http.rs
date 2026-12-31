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
    Brotli,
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

fn encoding_quality(header: &str, encoding: &str) -> f32 {
    header
        .split(',')
        .filter_map(|entry| {
            let mut parts = entry.split(';');
            if !parts.next()?.trim().eq_ignore_ascii_case(encoding) {
                return None;
            }
            for option in parts {
                if let Some((key, value)) = option.split_once('=') {
                    if !key.trim().eq_ignore_ascii_case("q") {
                        continue;
                    }
                    return value
                        .trim()
                        .parse::<f32>()
                        .ok()
                        .filter(|q| (0. ..=1.).contains(q));
                }
            }
            Some(1.)
        })
        .fold(0., f32::max)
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
        if let Some((build, suffix)) = name
            .strip_prefix("app/")
            .and_then(|path| path.split_once('/'))
            .filter(|(build, _)| version(build))
        {
            // Versioned URLs are aliases for one exact build. In particular,
            // an older HTML entry must never get a newer WASM or script here.
            let bundled = matches!(
                suffix,
                "start.js"
                    | "zentrale_web.js"
                    | "zentrale_web_bg.wasm"
                    | "tikz-worker.js"
                    | "zentrale_tikz.wasm"
            ) || suffix.starts_with("snippets/") && suffix.ends_with(".js")
                || !suffix.contains('/') && suffix.ends_with(".css");
            if !bundled
                || !matches!(fs::read_to_string(root.join("app/VERSION")), Ok(current) if current.trim() == build)
            {
                return (Missing, asset);
            }
            asset.path = root.join("app").join(suffix);
            asset.cache = "public, max-age=31536000, immutable";
        }
    } else if name.starts_with("pdfjs/") {
        asset.policy = PDF.into();
    }

    let plain = file(&root, &asset.path);
    if app || asset.office {
        let variant = |extension: &str| {
            let mut path = asset.path.as_os_str().to_owned();
            path.push(extension);
            file(&root, Path::new(&path))
        };
        let gzip = variant(".gz");
        let brotli = name.ends_with(".wasm") && variant(".br");
        asset.vary = gzip || brotli;
        let gz_quality = if gzip {
            encoding_quality(encoding, "gzip")
        } else {
            0.
        };
        let br_quality = if brotli {
            encoding_quality(encoding, "br")
        } else {
            0.
        };
        if br_quality > 0. && br_quality >= gz_quality {
            return (Brotli, asset);
        }
        if gz_quality > 0. {
            return (Gzip, asset);
        }
        if gzip && !plain {
            return (Inflate, asset);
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
        assert_eq!(encoding_quality("br, GZIP;q=0.5", "gzip"), 0.5);
        for value in ["gzip;q=0", "gzip; q = 0", "gzip;q=nan", "br", "gzip;q=2"] {
            assert_eq!(encoding_quality(value, "gzip"), 0.);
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

    #[test]
    fn versioned_bundles_negotiate_encoding_without_serving_other_builds() {
        let root = std::env::temp_dir().join(format!("zentrale-bundle-{}", std::process::id()));
        let app = root.join("app");
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("VERSION"), b"0123456789abcdef0123\n").unwrap();
        fs::write(app.join("zentrale_web_bg.wasm.gz"), b"gzip").unwrap();
        fs::write(app.join("zentrale_web_bg.wasm.br"), b"brotli").unwrap();
        fs::write(app.join("zentrale_tikz.wasm.br"), b"brotli").unwrap();
        fs::write(app.join("tikz-worker.js"), b"worker").unwrap();
        for (name, body) in [
            ("tikz-worker.js", Body::File),
            ("zentrale_tikz.wasm", Body::Brotli),
        ] {
            let path = format!("/app/0123456789abcdef0123/{name}");
            let (response, asset) = route(&root, &path, "localhost", "br");
            assert_eq!(response, body);
            assert!(asset.cache.contains("immutable"));
            assert_eq!(
                route(&root, &path.replace("0123", "1234"), "localhost", "br").0,
                Body::Missing
            );
        }
        fs::write(app.join("index.html"), b"entry").unwrap();
        let path = "/app/0123456789abcdef0123/zentrale_web_bg.wasm";
        let (body, asset) = route(&root, path, "localhost", "gzip, br");
        assert_eq!(body, Body::Brotli);
        assert_eq!(asset.path, app.join("zentrale_web_bg.wasm"));
        assert!(asset.cache.contains("immutable"));
        assert!(asset.vary);
        assert_eq!(
            route(&root, path, "localhost", "br;q=0.2, gzip").0,
            Body::Gzip
        );
        assert_eq!(route(&root, path, "localhost", "br;q=0").0, Body::Inflate);
        assert_eq!(
            route(&root, "/app/zentrale_web_bg.wasm", "localhost", "br")
                .1
                .cache,
            "no-cache"
        );
        assert_eq!(
            route(
                &root,
                "/app/ff23456789abcdef0123/zentrale_web_bg.wasm",
                "localhost",
                "br"
            )
            .0,
            Body::Missing
        );
        assert_eq!(
            route(
                &root,
                "/app/0123456789abcdef0123/index.html",
                "localhost",
                ""
            )
            .0,
            Body::Missing
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
