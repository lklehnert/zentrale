//! A model grant is independent of effort. The reviewer follows the current
//! model unless a separate reviewer has been explicitly configured.
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn same(a: &Value, b: &Value) -> bool {
    a["modelId"].as_str().is_some_and(|s| !s.is_empty())
        && a["providerId"] == b["providerId"]
        && a["modelId"] == b["modelId"]
}

// Only the ordered SQLite projection enters this function. The final two
// rows are the main and reviewer defaults, even when either is unset.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn publish(rows: &str, revision: i32, count: usize) -> Result<String, String> {
    let bad = "invalid model policy";
    let rows: Vec<Value> = serde_json::from_str(rows).map_err(|_| bad)?;
    if count > 1000 || rows.len() != count + 2 {
        return Err(bad.into());
    }
    let mut policy = json!({"configured":true,"revision":revision,"presets":[],"defaults":{}});
    let mut list = Vec::with_capacity(count);
    for (index, mut row) in rows.into_iter().enumerate() {
        let mut item = row["choice"].take();
        let (provider, model) = identity(&item).ok_or(bad)?;
        let effort = item["reasoningLevel"].as_str().ok_or(bad)?;
        let reviewer = index > count;
        if index >= count && provider.is_empty() && model.is_empty() && effort.is_empty() {
            continue;
        }
        if provider.is_empty() || model.is_empty() {
            return Err("select a provider and one of its discovered models".into());
        }
        if row["owner"].as_str().is_some_and(|s| !s.is_empty()) {
            return Err("model provider is not available in this conversation".into());
        }
        for key in ["denied", "unavailable"] {
            let error = row[key].as_str().ok_or(bad)?;
            if !error.is_empty() {
                return Err(error.into());
            }
        }
        let levels = match &row["model"]["reasoningLevels"] {
            Value::Null => String::new(),
            Value::Array(values) => values
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()
                .ok_or(bad)?
                .join(" "),
            _ => return Err(bad.into()),
        };
        let level = crate::effort::select(
            row["kind"].as_str().unwrap_or_default(),
            model,
            &levels,
            effort,
            None,
            reviewer,
        )?;
        item["reasoningLevel"] = json!(level);
        if index < count {
            list.push(item);
        } else {
            if !list.iter().any(|m| same(m, &item)) {
                return Err("a default must be one of the released model presets".into());
            }
            policy["defaults"][if reviewer { "approver" } else { "main" }] = item;
        }
    }
    policy["presets"] = Value::Array(list);
    normalize(&mut policy, None).ok_or(bad)?;
    Ok(policy.to_string())
}

pub fn normalize(policy: &mut Value, edit: Option<(&Value, bool)>) -> Option<()> {
    policy.as_object()?;
    if !(policy["defaults"].is_null() || policy["defaults"].is_object()) {
        return None;
    }
    let mut models = match policy["presets"].take() {
        Value::Array(list) => list,
        Value::Null => vec![],
        _ => return None,
    };
    if models.iter().any(|m| !m.is_object()) {
        return None;
    }
    let defaults = &mut policy["defaults"];
    if let Some((choice, enabled)) = edit {
        if !same(choice, choice) || choice["providerId"].as_str().is_none_or(str::is_empty) {
            return None;
        }
        let matches = |m: &Value| same(m, choice);
        models.retain(|m| !matches(m));
        if enabled {
            models.push(choice.clone());
            if matches(&defaults["main"]) {
                defaults["main"] = choice.clone();
            }
        } else {
            for role in ["main", "approver"] {
                if matches(&defaults[role]) {
                    defaults[role] = json!({});
                }
            }
        }
    }
    let mut seen = BTreeSet::new();
    models.retain_mut(|m| {
        if same(m, &defaults["main"])
            && defaults["main"]["reasoningLevel"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        {
            m["reasoningLevel"] = defaults["main"]["reasoningLevel"].clone();
        }
        seen.insert((
            m["providerId"].as_str().unwrap_or_default().to_owned(),
            m["modelId"].as_str().unwrap_or_default().to_owned(),
        ))
    });
    policy["presets"] = Value::Array(models);
    Some(())
}

// Merge the active policies once, in the import transaction. The old
// unconfigured selector exposed installation defaults to ordinary users.
// A conflict cannot authorize sending data to an additional model.
pub fn consolidate(snapshot: &str) -> Option<String> {
    let source: Value = serde_json::from_str(snapshot).ok()?;
    fn read(value: &Value) -> Option<Value> {
        let raw = value.as_str().unwrap_or_default();
        if raw.is_empty() {
            return Some(json!({}));
        }
        let mut parsed: Value = serde_json::from_str(raw).ok()?;
        normalize(&mut parsed, None)?;
        if !parsed["configured"].is_null() && !parsed["configured"].is_boolean() {
            return None;
        }
        Some(parsed)
    }
    let mut chat = read(&source["chat"])?;
    let previous = read(&source["project"])?;
    let configured = chat["configured"] == true;
    let shared = source["shared"] == 1;
    if !configured && (!shared || previous["configured"] != true) {
        return Some(String::new());
    }
    if shared {
        let raw = source["defaults"].as_str().unwrap_or_default();
        let defaults: Value = if raw.is_empty() || configured && previous["configured"] == true {
            json!({})
        } else {
            serde_json::from_str(raw).ok()?
        };
        let presets: Vec<_> = ["main", "approver"]
            .iter()
            .map(|key| &defaults[key])
            .filter(|item| same(item, item))
            .collect();
        let mut inherited = json!({"defaults":defaults,"presets":presets});
        normalize(&mut inherited, None)?;
        if !configured {
            chat = inherited.clone();
        }
        let other = if previous["configured"] == true {
            &previous
        } else {
            &inherited
        };
        let allowed: BTreeSet<_> = other["presets"]
            .as_array()?
            .iter()
            .map(identity)
            .collect::<Option<_>>()?;
        chat["presets"]
            .as_array_mut()?
            .retain(|m| identity(m).is_some_and(|key| allowed.contains(&key)));
    }
    chat["configured"] = json!(true);
    chat.as_object_mut()?.remove("revision");
    for role in ["main", "approver"] {
        if !chat["presets"]
            .as_array()?
            .iter()
            .any(|m| same(m, &chat["defaults"][role]))
        {
            chat["defaults"][role] = json!({});
        }
    }
    Some(chat.to_string())
}

fn identity(m: &Value) -> Option<(&str, &str)> {
    Some((m["providerId"].as_str()?, m["modelId"].as_str()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_common_grants_survive_a_merge() {
        let a = json!({"providerId":"p","modelId":"a","reasoningLevel":"high"});
        let b = json!({"providerId":"q","modelId":"a"});
        let chat = json!({"configured":true,"presets":[a,b],"defaults":{"main":a,"approver":b}});
        let workspace = json!({"configured":true,"presets":[b]});
        let run = |c: &Value, p: &Value, shared: bool| {
            let raw = json!({"chat":c.to_string(),"project":p.to_string(),"shared":i32::from(shared),
                "defaults":json!({"main":a,"approver":a}).to_string()});
            serde_json::from_str::<Value>(&consolidate(&raw.to_string()).unwrap()).unwrap()
        };
        let merged = run(&chat, &workspace, true);
        assert_eq!(merged["presets"], json!([b]));
        assert_eq!(merged["defaults"], json!({"main":{},"approver":b}));
        assert_eq!(run(&chat, &workspace, false), chat);
        assert_eq!(run(&chat, &json!({}), true)["presets"], json!([a]));
        assert_eq!(run(&json!({}), &workspace, true)["presets"], json!([]));
        let empty = json!({"chat":chat.to_string(),"shared":1});
        let empty: Value = serde_json::from_str(&consolidate(&empty.to_string()).unwrap()).unwrap();
        assert_eq!(empty["presets"], json!([]));
        assert_eq!(consolidate("{}"), Some(String::new()));
        assert!(consolidate(r#"{"chat":"{bad"}"#).is_none());
    }
    #[test]
    fn old_grants_collapse_and_reediting_preserves_other_choices() {
        for broken in ["[]", "false", r#"{"presets":[0]}"#, r#"{"defaults":true}"#] {
            let mut value = serde_json::from_str(broken).unwrap();
            assert!(normalize(&mut value, None).is_none());
        }
        let a = json!({"providerId":"p","modelId":"a","reasoningLevel":"low"});
        let mut high = a.clone();
        high["reasoningLevel"] = json!("high");
        let b = json!({"providerId":"q","modelId":"a","reasoningLevel":"low"});
        let mut result = json!({"presets":[a,high,b],"defaults":{"main":high,"approver":b}});
        normalize(&mut result, None).unwrap();
        assert_eq!(result["presets"], json!([high, b]));
        normalize(&mut result, Some((&a, true))).unwrap();
        assert_eq!(result["defaults"], json!({"main":a,"approver":b}));
        normalize(&mut result, Some((&b, false))).unwrap();
        assert_eq!(result["presets"], json!([a]));
        assert_eq!(result["defaults"]["approver"], json!({}));
    }
}
