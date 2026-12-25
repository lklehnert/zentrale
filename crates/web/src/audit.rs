//! Imported reviewer threads contain both proposals and execution receipts.
//! A proposal can explain a decision, but only a recorded receipt can grant it.
use serde_json::Value;
use std::ops::Range;

#[cfg(target_arch = "wasm32")]
pub(crate) mod view;

#[derive(Default)]
struct Review {
    request: usize,
    context: Value,
    decision: Value,
    steps: Range<usize>,
    receipt: Option<usize>,
}

fn object(s: &str) -> Value {
    let source = s.trim();
    let source = source
        .strip_prefix("```json")
        .or_else(|| source.strip_prefix("```"))
        .and_then(|body| body.strip_suffix("```"))
        .unwrap_or(source);
    serde_json::from_str(source).unwrap_or_default()
}
fn args(v: &Value) -> Value {
    v.as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(|| v.clone())
}
fn group(messages: &[Value]) -> Vec<Review> {
    let mut list = Vec::<Review>::new();
    let mut active = false;
    for (i, m) in messages.iter().enumerate() {
        let value = if matches!(m["role"].as_str(), Some("assistant" | "event")) {
            object(m["content"].as_str().unwrap_or_default())
        } else {
            Value::Null
        };
        if m["role"] == "event" && value["action"].as_str().is_some_and(|s| !s.is_empty()) {
            list.push(Review {
                request: i,
                context: value,
                steps: i + 1..i + 1,
                ..Review::default()
            });
            active = true;
            continue;
        }
        let goal = active
            && list
                .last()
                .is_some_and(|r| r.context["action"] == "goal_completion");
        let done = if goal {
            matches!(
                value["status"].as_str(),
                Some("complete" | "continue" | "blocked" | "paused")
            )
        } else {
            value["allowed"].is_boolean()
                && value.get("reason").is_none_or(Value::is_string)
                && value.get("blanket").is_none_or(Value::is_boolean)
        };
        if done && m["role"] == "assistant" {
            if !active {
                list.push(Review {
                    request: i,
                    steps: i..i,
                    ..Review::default()
                })
            }
            list.last_mut().unwrap().decision = value;
            active = false;
        } else if active {
            list.last_mut().unwrap().steps.end = i + 1;
        }
    }
    list
}

// Timestamps in historical databases may have offsets and nanoseconds.
// The browser resolves the timezone. Preserve submillisecond ordering.
fn timestamp(value: &Value, millis: impl Fn(&str) -> f64) -> Option<(i64, u32)> {
    let s = value["createdAt"].as_str()?;
    let time = millis(s);
    if !time.is_finite() {
        return None;
    }
    let mut digits = s
        .split_once('.')
        .map(|(_, tail)| tail)
        .unwrap_or_default()
        .bytes()
        .take_while(u8::is_ascii_digit);
    let mut ns = 0;
    for _ in 0..9 {
        ns = 10 * ns + u32::from(digits.next().unwrap_or(b'0') - b'0')
    }
    if digits.next().is_some() {
        return None;
    }
    Some(((time as i64).div_euclid(1000), ns))
}

fn reviews(messages: &[Value], approvals: &[Value], millis: impl Fn(&str) -> f64) -> Vec<Review> {
    let mut list = group(messages);
    let mut receipts: Vec<_> = approvals
        .iter()
        .enumerate()
        .filter_map(|(i, a)| {
            if a["id"].as_str().is_none_or(str::is_empty) || !a["allowed"].is_boolean() {
                return None;
            }
            Some((timestamp(a, &millis)?, i, args(&a["arguments"])))
        })
        .collect();
    receipts.sort_by_key(|r| r.0);
    let mut end = Some((i64::MAX, 0u32));
    let mut claimed = std::collections::BTreeSet::new();
    for r in list.iter_mut().rev().filter(|r| r.context.is_object()) {
        let request = &messages[r.request];
        let start = timestamp(request, &millis);
        let limit = std::mem::replace(&mut end, start);
        let (Some(start), Some(limit)) = (start, limit) else {
            continue;
        };
        if r.context["action"] == "goal_completion" || start >= limit {
            continue;
        }
        let input = args(&r.context["arguments"]);
        let first = receipts.partition_point(|record| record.0 < start);
        let mut matches = receipts[first..]
            .iter()
            .take_while(|record| record.0 < limit)
            .filter(|(_, i, v)| {
                let a = &approvals[*i];
                a["tool"] == r.context["action"]
                    && *v == input
                    && (request["callId"].as_str().is_none_or(str::is_empty)
                        || a["callId"].as_str().is_none_or(str::is_empty)
                        || a["callId"] == request["callId"])
            });
        if let Some((_, i, _)) = matches.next()
            && matches.next().is_none()
            && claimed.insert(approvals[*i]["id"].as_str().unwrap())
        {
            r.receipt = Some(*i)
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn proposals_are_never_receipts_and_boundaries_preserve_nanoseconds() {
        let request = |t: &str| json!({"role":"event","createdAt":t,"content":r#"{"action":"exec","arguments":{"b":2,"a":1}}"#});
        let proposal = json!({"role":"assistant","content":"```json\n{\"allowed\":true}\n```"});
        let messages = [
            proposal.clone(),
            request("s.123000100Z"),
            json!({"role":"tool"}),
            proposal,
            request("s.123000300Z"),
        ];
        let stamp = |_: &str| 123.;
        let receipt = json!({"id":"a","tool":"exec","createdAt":"s.123000300Z","arguments":r#"{"a":1,"b":2}"#,"allowed":false});
        let list = reviews(&messages, std::slice::from_ref(&receipt), stamp);
        assert_eq!(list.len(), 3);
        assert!(list[0].receipt.is_none() && list[1].receipt.is_none());
        assert_eq!(list[1].steps, 2..3);
        assert_eq!(list[2].receipt, Some(0));
        for (k, v) in [
            ("createdAt", json!("s.123000099Z")),
            ("tool", json!("apply_patch")),
            ("arguments", json!({"a":1,"b":"2"})),
            ("allowed", json!("true")),
        ] {
            let mut other = receipt.clone();
            other[k] = v;
            assert!(
                reviews(&messages, &[other], stamp)
                    .iter()
                    .all(|r| r.receipt.is_none())
            );
        }
        assert!(
            reviews(&messages, &[receipt.clone(), receipt], stamp)
                .iter()
                .all(|r| r.receipt.is_none())
        );
    }
}
