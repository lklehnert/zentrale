//! Resolve Markdown file references in the conversation that displayed them.
//! A link cannot specify a different chat, a host directory or a transport.
use zentrale_engine::attachments::chat_path;

const SCRATCH: &str = "/tmp/zentrale/";
const GUEST: &str = "/home/zentrale/project/";

fn reference(href: &str) -> Option<(&str, Option<u32>)> {
    let path = href.split(['?', '#']).next().filter(|s| !s.is_empty())?;
    let (file, line) = if let Some((file, digits)) = path.rsplit_once(':')
        && !digits.is_empty()
        && digits.bytes().all(|c| c.is_ascii_digit())
    {
        // A filename with a line suffix must not turn a URI scheme into a file.
        if !file.contains(['/', '.'])
            && !matches!(
                file.to_ascii_lowercase().as_str(),
                "readme" | "license" | "makefile" | "dockerfile"
            )
        {
            return None;
        }
        (file, digits.parse().ok())
    } else {
        (
            path,
            href.rsplit_once('#')
                .and_then(|(_, s)| s.strip_prefix(['L', 'l'])?.parse().ok()),
        )
    };
    Some((file, line.filter(|&n| n > 0)))
}

fn resolve(path: &str, group: &str, directory: &str, document: &str) -> Option<String> {
    if path.is_empty()
        || path.starts_with("//")
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || path.split('/').next()?.contains(':')
    {
        return None;
    }
    let nested = !document.is_empty() && !path.starts_with('/');
    let scratch = path.starts_with(SCRATCH) || nested && document.starts_with(SCRATCH);
    let mut parts = Vec::new();
    if nested {
        let doc = document.strip_prefix(SCRATCH).unwrap_or(document);
        parts.extend(doc.split('/'));
        parts.pop();
    }
    let relative = if let Some(local) = path.strip_prefix(GUEST) {
        local
    } else if path.starts_with('/') && !group.is_empty() {
        let root = directory.trim_end_matches('/');
        path.strip_prefix(SCRATCH)
            .or_else(|| {
                (!root.is_empty())
                    .then_some(path)?
                    .strip_prefix(root)?
                    .strip_prefix('/')
            })
            .or_else(|| {
                path.split_once(&format!("/projects/project-{group}/"))
                    .map(|(_, p)| p)
            })?
    } else {
        path
    };
    if relative.starts_with('/') || scratch && group.is_empty() {
        return None;
    }
    for part in relative.split('/') {
        match part {
            "" | "." => (),
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    let name = parts.join("/");
    if name.is_empty() {
        return None;
    }
    if group.is_empty() {
        chat_path(&name)?;
    }
    Some(if scratch {
        format!("{SCRATCH}{name}")
    } else {
        name
    })
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::*;
    use web_sys::{UrlSearchParams, js_sys::decode_uri_component};
    use zentrale_engine::attachments::valid_id;

    pub(crate) fn url(group: &str, agent: &str, path: &str) -> Option<String> {
        if !valid_id(agent) {
            return None;
        }
        let query = UrlSearchParams::new().ok()?;
        let route = if group.is_empty() {
            format!("chat/{agent}")
        } else if valid_id(group) {
            query.set("agent", agent);
            group.to_owned()
        } else {
            return None;
        };
        query.set("path", path);
        Some(format!("/workspace-file/{route}?{}", query.to_string()))
    }

    pub(crate) fn manual(group: &str, agent: &str, path: &str) -> Option<String> {
        url(group, agent, &resolve(path, group, "", "")?)
    }

    fn location(
        href: &str,
        group: &str,
        agent: &str,
        directory: &str,
        document: &str,
    ) -> Option<(String, String, Option<u32>)> {
        let (file, line) = reference(href)?;
        let decoded = decode_uri_component(file).ok()?.as_string()?;
        let path = resolve(&decoded, group, directory, document)?;
        let url = url(group, agent, &path)?;
        Some((path, url, line))
    }

    // Both clients use the same decoder and scope checks, including references
    // inside a Markdown document. Only explicitly activated links open a viewer.
    #[wasm_bindgen::prelude::wasm_bindgen]
    pub fn workspace_location(
        href: &str,
        group: &str,
        agent: &str,
        directory: &str,
        document: &str,
    ) -> Option<String> {
        let (path, url, line) = location(href, group, agent, directory, document)?;
        Some(serde_json::json!({"path":path,"url":url,"line":line}).to_string())
    }

    pub(crate) fn link(href: &str, group: &str, agent: &str) -> Option<String> {
        let (_, mut url, line) = location(href, group, agent, "", "")?;
        if let Some(n) = line {
            url.push_str(&format!("#L{n}"));
        }
        Some(url)
    }
}
#[cfg(target_arch = "wasm32")]
pub(crate) use browser::{link, manual};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn references_stay_in_the_selected_tree() {
        for path in [
            "",
            "/tmp/zentrale/key",
            "/etc/passwd",
            "//server",
            "/workspace-file/chat/other",
            "x:secret",
            "a\\b",
            ".zentrale-tmp/file",
            "a/../../b",
            "dir/\nfile",
        ] {
            assert_eq!(resolve(path, "", "", ""), None, "{path}");
        }
        assert_eq!(
            resolve("../notes #1.txt", "", "", "docs/README.md").as_deref(),
            Some("notes #1.txt")
        );
        assert_eq!(resolve("../../notes", "", "", "docs/README.md"), None);
        assert_eq!(
            resolve("/home/zentrale/project/code.rs", "", "", "docs/README.md").as_deref(),
            Some("code.rs")
        );
        assert_eq!(
            resolve("../file", "old", "", "/tmp/zentrale/docs/a.md").as_deref(),
            Some("/tmp/zentrale/file")
        );
        assert_eq!(
            resolve("/srv/proj/tmp", "old", "/srv/proj/", "").as_deref(),
            Some("tmp")
        );
        assert_eq!(
            resolve("/mnt/projects/project-old/a", "old", "", "").as_deref(),
            Some("a")
        );
        assert_eq!(
            resolve("/mnt/projects/project-other/a", "old", "", ""),
            None
        );
        assert_eq!(reference("README.md:11"), Some(("README.md", Some(11))));
        assert_eq!(reference("doc.rs#L9"), Some(("doc.rs", Some(9))));
        assert_eq!(reference("javascript:11"), None);
    }
}
