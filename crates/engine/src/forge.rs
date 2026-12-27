//! The host supplies an authenticated connection and a bounded response.
//! Never follow a pagination link or construct an origin from provider data.
use crate::chat::text;
use serde_json::{json, Value};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, PartialEq)]
enum Forge {
    GitHub,
    GitLab,
    Gitea,
}

fn segment(s: &str) -> Result<&str> {
    if matches!(s, "" | "." | "..")
        || s.contains(['/', '\\', '%', '?', '#'])
        || s.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("invalid Git repository identifier");
    }
    Ok(s)
}

fn id(row: &Value) -> Result<i64> {
    row["id"]
        .as_i64()
        .filter(|n| *n > 0)
        .ok_or("invalid Git provider identifier")
}

impl Forge {
    fn path(self, reference: &str) -> Result<String> {
        if self == Self::GitLab {
            let id = reference
                .parse::<i64>()
                .ok()
                .filter(|i| *i > 0)
                .ok_or("invalid GitLab repository identifier")?;
            return Ok(format!("/projects/{id}"));
        }
        let (owner, name) = reference
            .split_once('/')
            .ok_or("invalid Git repository identifier")?;
        Ok(format!("/repos/{}/{}", segment(owner)?, segment(name)?))
    }

    fn repository(self, row: &Value) -> Result<Value> {
        let identity = id(row)?.to_string();
        let perms = &row["permissions"];
        let (name, ssh, web, private, admin) = if self == Self::GitLab {
            let elevated = |key: &str| perms[key]["access_level"].as_i64().is_some_and(|n| n >= 40);
            (
                "path_with_namespace",
                "ssh_url_to_repo",
                "web_url",
                row["visibility"] != "public",
                elevated("project_access") || elevated("group_access"),
            )
        } else {
            (
                "full_name",
                "ssh_url",
                "html_url",
                row["private"] != false,
                perms["admin"] == true,
            )
        };
        let full = text(&row[name]);
        let reference = if self == Self::GitLab {
            &identity
        } else {
            full
        };
        self.path(reference)?;
        Ok(
            json!({"id":reference,"identity":identity,"name":text(&row["name"]),"fullName":full,
            "sshUrl":text(&row[ssh]),"webUrl":text(&row[web]),"private":private,"canManageDeployKeys":admin}),
        )
    }

    fn namespace(self, row: &Value) -> Result<Value> {
        if self == Self::GitLab {
            return Ok(
                json!({"id":id(row)?.to_string(),"name":text(&row["full_path"]),"personal":row["kind"]=="user"}),
            );
        }
        let name = if self == Self::GitHub {
            text(&row["login"])
        } else {
            row["username"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| text(&row["name"]))
        };
        Ok(json!({"id":segment(name)?,"name":name}))
    }

    fn key(self, row: &Value) -> Result<Value> {
        let writable = if self == Self::GitLab {
            row["can_push"] == true
        } else {
            row["read_only"] == false
        };
        Ok(
            json!({"id":id(row)?,"publicKey":text(&row["key"]),"writable":writable,"title":text(&row["title"])}),
        )
    }

    fn create(self, user: &str, data: &Value) -> Result<Value> {
        let owner = text(&data["namespaceId"]);
        let name = text(&data["name"]);
        let private = data["private"]
            .as_bool()
            .ok_or("missing repository visibility")?;
        let description = text(&data["description"]);
        if self == Self::GitLab {
            let id = owner
                .parse::<i64>()
                .ok()
                .filter(|i| *i > 0)
                .ok_or("select a GitLab namespace")?;
            let visibility = if private { "private" } else { "public" };
            Ok(
                json!({"path":"/projects","body":{"namespace_id":id,"visibility":visibility,
                "name":name,"path":name,"description":description,"initialize_with_readme":false}}),
            )
        } else {
            let path = if owner == user {
                "/user/repos".into()
            } else {
                format!("/orgs/{}/repos", segment(owner)?)
            };
            Ok(
                json!({"path":path,"body":{"name":name,"description":description,"private":private,"auto_init":false}}),
            )
        }
    }

    fn page(self, op: &str, reference: &str, page: u32) -> Result<String> {
        let path = match op {
            "repos" => match self {
                Self::GitLab => "/projects?membership=true&order_by=last_activity_at",
                Self::GitHub => {
                    "/user/repos?affiliation=owner,collaborator,organization_member&sort=updated"
                }
                Self::Gitea => "/user/repos",
            }
            .to_owned(),
            "namespaces" => if self == Self::GitLab {
                "/namespaces"
            } else {
                "/user/orgs"
            }
            .to_owned(),
            "keys" => self.keys(reference)?,
            _ => return Err("unknown Git operation"),
        };
        let sep = if path.contains('?') { '&' } else { '?' };
        let size = if self == Self::Gitea {
            "limit"
        } else {
            "per_page"
        };
        Ok(format!("{path}{sep}{size}=100&page={page}"))
    }

    fn keys(self, reference: &str) -> Result<String> {
        let suffix = if self == Self::GitLab {
            "deploy_keys"
        } else {
            "keys"
        };
        Ok(format!("{}/{suffix}", self.path(reference)?))
    }
}

// External context is displayed as an untrusted source. Only an exact
// issue or PR on github.com may be fetched, without account credentials.
fn task_source(reference: &str, page: u32, raw: &str) -> Result<Value> {
    use std::sync::LazyLock;
    static LINK: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"^(?i:https://github\.com)/([a-zA-Z0-9][a-zA-Z0-9-]{0,38})/([a-zA-Z0-9_.-]{1,100})/(issues|pull)/([1-9][0-9]{0,18})/?$"
    ).unwrap()
    });
    let path = reference
        .trim()
        .split(['?', '#'])
        .next()
        .unwrap_or_default();
    let m = LINK
        .captures(path)
        .filter(|m| reference.len() <= 512 && !matches!(&m[2], "." | ".."))
        .ok_or("Enter an HTTPS URL for a GitHub issue or pull request")?;
    let issue = &m[3] == "issues";
    if page == 0 {
        let kind = if issue { "issues" } else { "pulls" };
        return Ok(json!({"path":format!("/repos/{}/{}/{kind}/{}", &m[1], &m[2], &m[4])}));
    }
    let url = format!("https://github.com/{}/{}/{}/{}", &m[1], &m[2], &m[3], &m[4]);
    let invalid = "GitHub did not return the requested issue or pull request";
    let v: Value = serde_json::from_str(raw).map_err(|_| invalid)?;
    if !text(&v["html_url"]).eq_ignore_ascii_case(&url)
        || text(&v["title"]).trim().is_empty()
        || issue && !v["pull_request"].is_null()
        || !(v["body"].is_null() || v["body"].is_string())
    {
        return Err(invalid);
    }
    let limit = |s: &str, n| match s.char_indices().nth(n) {
        Some((end, _)) => format!("{}…", &s[..end]),
        None => s.to_owned(),
    };
    Ok(
        json!({"item": {"url":url,"title":limit(text(&v["title"]),256),
        "description":limit(text(&v["body"]),4000)}}),
    )
}

// page 0 plans the initial request. Each reply yields normalized records
// and, for catalogs only, the next path on the same connection.
pub fn step(
    kind: &str,
    user: &str,
    op: &str,
    reference: &str,
    input: &str,
    page: u32,
    raw: &str,
) -> Result<Value> {
    let forge = match kind {
        "github" => Forge::GitHub,
        "gitlab" => Forge::GitLab,
        "gitea" | "forgejo" => Forge::Gitea,
        _ => return Err("unknown Git provider"),
    };
    if op == "task" && forge == Forge::GitHub {
        return task_source(reference, page, raw);
    }
    let parse = |s: &str| {
        serde_json::from_str::<Value>(s).map_err(|_| "Git provider returned invalid JSON")
    };
    if page == 0 {
        return match op {
            "repo" => Ok(json!({"path":forge.path(reference)?})),
            "create" => forge.create(user, &parse(input)?),
            "add-key" => {
                let mut body = parse(input)?;
                if !body.is_object() {
                    return Err("invalid deploy key request");
                }
                let writable = body
                    .as_object_mut()
                    .unwrap()
                    .remove("writable")
                    .and_then(|value| value.as_bool())
                    .unwrap_or_default();
                if forge == Forge::GitLab {
                    body["can_push"] = json!(writable)
                } else {
                    body["read_only"] = json!(!writable)
                }
                Ok(json!({"path":forge.keys(reference)?,"body":body}))
            }
            "delete-key" => {
                let key = input
                    .parse::<i64>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("invalid deploy key")?;
                Ok(json!({"path":format!("{}/{key}",forge.keys(reference)?)}))
            }
            _ => Ok(json!({"path":forge.page(op,reference,1)?})),
        };
    }
    let reply = parse(raw)?;
    match op {
        "repo" | "create" => return Ok(json!({"item":forge.repository(&reply)?})),
        "add-key" => return Ok(json!({"item":forge.key(&reply)?})),
        _ => {}
    }
    let rows = reply
        .as_array()
        .ok_or("Git provider returned an invalid catalog")?;
    let mut items = Vec::with_capacity(rows.len());
    if page == 1 && op == "namespaces" && forge != Forge::GitLab && !user.is_empty() {
        items.push(json!({"id":user,"name":user,"personal":true}));
    }
    for row in rows {
        items.push(match op {
            "repos" => forge.repository(row)?,
            "namespaces" => forge.namespace(row)?,
            "keys" => forge.key(row)?,
            _ => return Err("unknown Git operation"),
        });
    }
    let mut result = json!({"items":items});
    // Self-hosted instances may clamp the requested size below 100.
    if !rows.is_empty() && (forge == Forge::Gitea || rows.len() >= 100) {
        if page >= 100 || rows.len() > 100 {
            return Err("Git catalog exceeds the page limit");
        }
        result["path"] = json!(forge.page(op, reference, page + 1)?);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_repository_routes_and_key_capabilities_are_rejected() {
        for name in [
            "org/.", "../repo", "a/b/c", "org/%2e", "org/a?b", "org/a#b", "org/a\\b", "owner/",
        ] {
            assert!(Forge::GitHub.path(name).is_err());
        }
        for id in ["0", "-1", "12/issues", "1?2"] {
            assert!(Forge::GitLab.path(id).is_err());
        }
        for row in [
            json!({"id":0}),
            json!({"id":1.1}),
            json!({"id":"1"}),
            json!({}),
        ] {
            assert!(Forge::GitLab.repository(&row).is_err());
            assert!(Forge::GitHub.key(&row).is_err());
        }
        for forge in [Forge::GitLab, Forge::GitHub, Forge::Gitea] {
            assert_eq!(
                forge
                    .key(&json!({"id":1, "read_only":0,"can_push":"true"}))
                    .unwrap()["writable"],
                false
            );
        }
    }

    #[test]
    fn pages_use_only_the_configured_api_and_stop_at_the_limit() {
        let list = |kind, page, raw: &str| step(kind, "me", "keys", "org/repo", "", page, raw);
        let tiny = r#"[{"id":1,"url":"https://other.invalid"}]"#;
        assert_eq!(list("github", 1, tiny).unwrap()["path"], Value::Null);
        assert_eq!(
            list("forgejo", 1, tiny).unwrap()["path"],
            "/repos/org/repo/keys?limit=100&page=2"
        );
        assert!(list("forgejo", 100, tiny).is_err());
        assert!(list("gitea", 100, "[]").is_ok());
        assert!(list("gitea", 1, "null").is_err());
        let full = json!(vec![json!({"id":1}); 100]).to_string();
        assert_eq!(
            list("github", 1, &full).unwrap()["path"],
            "/repos/org/repo/keys?per_page=100&page=2"
        );
    }
}
