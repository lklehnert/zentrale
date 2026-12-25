//! A model grant is independent of effort. The reviewer follows the current
//! model unless a separate reviewer has been explicitly configured.
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn same(a: &Value, b: &Value) -> bool {
    a["modelId"].as_str().is_some_and(|s| !s.is_empty())
        && a["providerId"] == b["providerId"]
        && a["modelId"] == b["modelId"]
}

pub fn policy(raw: &str, edit: &str, enabled: bool, default: bool) -> Option<String> {
    let mut policy: Value = serde_json::from_str(raw).ok()?;
    normalize(&mut policy, edit, enabled, default)?;
    Some(policy.to_string())
}

pub fn normalize(policy: &mut Value, edit: &str, enabled: bool, default: bool) -> Option<()> {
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
    if !edit.is_empty() {
        let choice: Value = serde_json::from_str(edit).ok()?;
        if !same(&choice, &choice) || choice["providerId"].as_str().is_none_or(str::is_empty) {
            return None;
        }
        if models.is_empty() {
            for role in ["main", "approver"] {
                let item = &defaults[role];
                if same(item, item) {
                    models.push(item.clone());
                }
            }
        }
        let matches = |m: &Value| same(m, &choice);
        models.retain(|m| !matches(m));
        if enabled {
            models.push(choice.clone());
            if default || matches(&defaults["main"]) {
                defaults["main"] = choice;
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
        normalize(&mut parsed, "", false, false)?;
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
        normalize(&mut inherited, "", false, false)?;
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
            assert!(policy(broken, "", false, false).is_none());
        }
        let a = json!({"providerId":"p","modelId":"a","reasoningLevel":"low"});
        let mut high = a.clone();
        high["reasoningLevel"] = json!("high");
        let b = json!({"providerId":"q","modelId":"a","reasoningLevel":"low"});
        let original = json!({"presets":[a,high,b],"defaults":{"main":high,"approver":b}});
        let read = |s: String| serde_json::from_str::<Value>(&s).unwrap();
        let initial = policy(&original.to_string(), "", false, false).unwrap();
        assert_eq!(read(initial.clone())["presets"], json!([high, b]));
        let result = policy(&initial, &a.to_string(), true, false).unwrap();
        assert_eq!(
            read(result.clone())["defaults"],
            json!({"main":a,"approver":b})
        );
        let result = read(policy(&result, &b.to_string(), false, false).unwrap());
        assert_eq!(result["presets"], json!([a]));
        assert_eq!(result["defaults"]["approver"], json!({}));
    }
}
