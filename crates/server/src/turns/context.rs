//! Bound the working context sent to the model, independently of how long
//! the task runs. The recovery journal still contains the original receipts.
use super::*;

pub(super) const DEFAULT_WINDOW: usize = 32_000;

const OMITTED: &str = "Earlier tool results have been left out of the model context. They already ran. Continue the task using the recent results and any progress notes in the workspace.";

pub(super) fn model_window(db: &Connection, provider: &str, model: &str) -> Result<usize> {
    let tokens = db
        .query_row(
            "SELECT coalesce(e.data->>'contextWindow', m.data->>'contextWindow')
         FROM discovered_models m LEFT JOIN model_estimates e USING(provider_id,model_id)
         WHERE m.provider_id=? AND m.model_id=?",
            [provider, model],
            |r| r.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten();
    Ok(tokens
        .and_then(|n| usize::try_from(n).ok())
        .filter(|&n| n > 0)
        .unwrap_or(DEFAULT_WINDOW))
}

fn starts_round(message: &Value) -> bool {
    message["role"] == "assistant"
        && message["tool_calls"]
            .as_array()
            .is_some_and(|calls| !calls.is_empty())
}

/// Keep complete tool rounds, including the newest result, and preserve the
/// original conversation. Call this only between rounds.
pub(super) fn fit(messages: &mut Vec<Value>, bytes: usize) {
    let mut remaining = bytes;
    let mut covered = 0;
    let mut results_bytes = 0;
    let mut results = 0;
    let mut cutoff = None;
    for (index, message) in messages.iter().enumerate().rev() {
        if message["role"] == "tool" {
            results_bytes += message.to_string().len();
            results += 1;
        } else if starts_round(message) {
            let size = results_bytes + message.to_string().len();
            if covered != 0 && size > remaining {
                cutoff = Some(index + results);
                break;
            }
            remaining = remaining.saturating_sub(size);
            covered += size;
            results_bytes = 0;
            results = 0;
        }
    }
    let Some(cutoff) = cutoff else { return };
    let mut index = 0;
    let mut marker = None;
    let mut kept = 0;
    messages.retain(|message| {
        let drop = index <= cutoff
            && (starts_round(message)
                || message["role"] == "tool"
                || (message["role"] == "assistant" && message["content"] == OMITTED));
        index += 1;
        if drop {
            marker.get_or_insert(kept);
        } else {
            kept += 1;
        }
        !drop
    });
    if let Some(marker) = marker {
        messages.insert(marker, json!({"role":"assistant","content":OMITTED}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolling_context_keeps_whole_rounds_and_retains_the_original_request() {
        let user = json!({"role":"user","content":"Original task"});
        let steer = json!({"role":"user","content":"Use the second option"});
        let mut history = vec![user.clone()];
        for i in 0..1100 {
            let latest = format!("call-{i}");
            let sibling = format!("sibling-{i}");
            history.push(json!({"role":"assistant","tool_calls":[{"id":sibling},{"id":latest}]}));
            history.push(json!({"role":"tool","tool_call_id":sibling,"content":"Result one"}));
            history.push(json!({"role":"tool","tool_call_id":latest,"content":"Result two"}));
            if i == 500 {
                history.push(steer.clone());
            }
            fit(&mut history, 2048);
            let ids = history
                .iter()
                .filter(|item| item["role"] == "tool")
                .map(|item| &item["tool_call_id"]);
            let calls = history
                .iter()
                .filter_map(|item| item["tool_calls"].as_array())
                .flatten()
                .map(|call| &call["id"]);
            assert!(ids.eq(calls));
            assert!(
                history
                    .iter()
                    .any(|message| message["tool_call_id"] == latest)
            );
            assert!(history.len() < 40);
        }
        assert_eq!(history.first(), Some(&user));
        assert!(history.contains(&steer));
        assert_eq!(
            history
                .iter()
                .filter(|item| item["content"] == OMITTED)
                .count(),
            1
        );
    }
}
