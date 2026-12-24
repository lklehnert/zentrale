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
    Some(policy.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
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
