//! Decisions shared by the picker and the execution boundary. A personal
//! target can only be used by its owner, including on an admin account.
pub fn target(user: &str, admin: bool, granted: bool, owner: &str) -> bool {
    !user.is_empty()
        && if owner.is_empty() {
            admin || granted
        } else {
            owner == user
        }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Repository<'a> {
    Public(&'a str),
    Ssh(&'a str),
}

impl<'a> Repository<'a> {
    // The SSH transport additionally validates host, path and username before use.
    pub fn parse(raw: &'a str) -> Option<Self> {
        if raw.len() > 4096
            || raw.contains(['?', '#', '\\'])
            || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return None;
        }
        if let Some(https) = raw.strip_prefix("https://") {
            let (host, path) = https.split_once('/')?;
            if !host.is_empty() && !host.contains(['@', '%']) && !path.trim_matches('/').is_empty()
            {
                return Some(Self::Public(raw));
            }
        } else {
            let (authority, path) = if let Some(ssh) = raw.strip_prefix("ssh://") {
                ssh.split_once('/')?
            } else {
                let (host, path) = raw.split_once(':')?;
                if !host.contains('@') || path.contains('@') {
                    return None;
                }
                (host, path)
            };
            let (user, host) = authority.split_once('@').unwrap_or(("git", authority));
            if !user.is_empty()
                && !user.starts_with('-')
                && user
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                && !host.is_empty()
                && !host.starts_with('-')
                && !host.contains(['@', '%', '/'])
                && !path.trim_matches('/').is_empty()
            {
                return Some(Self::Ssh(raw));
            }
        }
        None
    }
    pub fn is_ssh(self) -> bool {
        matches!(self, Self::Ssh(_))
    }
}

pub fn repositories(stored: &str, url: &str, remove: bool, writable: bool) -> Option<String> {
    let source = Repository::parse(url)?;
    let mut list: Vec<serde_json::Value> = if stored == "null" {
        vec![]
    } else {
        serde_json::from_str(stored).ok()?
    };
    list.retain(|entry| entry["url"] != url);
    if !remove {
        if writable && !source.is_ssh() {
            return None;
        }
        list.push(serde_json::json!({"url":url,"readOnly":!writable}));
    }
    serde_json::to_string(&list).ok()
}

pub fn git_path(path: &str) -> bool {
    matches!(path, "" | ".")
        || (path.len() <= 4096
            && !path.contains('\0')
            && path.split('/').all(|part| !matches!(part, "" | "." | "..")))
}

pub fn review(request: &serde_json::Value, writable: bool) -> Result<(), &'static str> {
    let get = |key: &str| request[key].as_str().unwrap_or_default();
    if !["path", "selected", "repository"]
        .iter()
        .all(|key| git_path(get(key)))
    {
        return Err("invalid Git path");
    }
    let action = get("action");
    if action.is_empty() {
        return Ok(());
    }
    if !writable || !matches!(action, "commit" | "push") {
        return Err("invalid Git action");
    }
    let revision = get("revision");
    if !get("path").is_empty()
        || get("repository").is_empty()
        || revision.len() != 64
        || !revision.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("invalid Git action target");
    }
    let message = get("message");
    if action == "commit"
        && (message.trim().is_empty() || message.len() > 4000 || message.contains('\0'))
    {
        return Err("enter a commit message of up to 4000 bytes");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_is_read_only_without_write_access() {
        use serde_json::json;
        for path in [
            "/etc/passwd",
            "..",
            "a/../b",
            "./foo",
            "folder//file",
            "f\0",
        ] {
            assert!(review(&json!({"path":path}), true).is_err());
        }
        assert!(review(&json!({"path":"docs/a [2].txt"}), false).is_ok());
        let mut r = json!({"action":"commit","repository":".","revision":"a".repeat(64),"message":"subject"});
        assert!(review(&r, false).is_err());
        assert!(review(&r, true).is_ok());
        r["message"] = json!(" ");
        assert!(review(&r, true).is_err());
        r["action"] = json!("push");
        assert!(review(&r, false).is_err());
        assert!(review(&r, true).is_ok());
        r["revision"] = json!("x".repeat(64));
        assert!(review(&r, true).is_err());
    }

    #[test]
    fn personal_machines_are_exclusive() {
        assert!(!target("alice", true, true, "bob"));
        assert!(!target("alice", false, false, ""));
        assert!(target("alice", false, false, "alice"));
        assert!(target("alice", false, true, ""));
    }
    #[test]
    fn repository_grants_are_explicit_and_idempotent() {
        let ssh = "git@example.org:org/project.git";
        let public = "https://example.org/repo";
        let a = repositories("null", ssh, false, false).unwrap();
        assert_eq!(repositories(&a, ssh, false, false), Some(a.clone()));
        let b = repositories(&a, public, false, false).unwrap();
        assert_eq!(repositories(&b, public, true, false), Some(a));
        assert!(repositories(&b, public, false, true).is_none());
        for url in [
            "file:///etc",
            "ssh://git:password@example.org/repo",
            "ssh://git%3Atoken@example.org/repo",
            "ssh://git@",
            "ssh://git@example.org/",
            "ssh://git@bad@host/repo",
            "https://x:y@example.org/src",
            "https://example.org/src?token=x",
            "git@a:repo\nignore",
        ] {
            assert!(Repository::parse(url).is_none());
        }
    }
}
