use super::{decoded, string};
use serde_json::Value;

pub fn summary_success(summary: &Value) -> Option<bool> {
    let content = &summary["content"];
    summary["success"]
        .as_bool()
        .or_else(|| receipt_success(content))
        .or_else(|| {
            // Older native summaries used plain text exclusively for errors
            // and the success markers handled by receipt_success.
            (matches!(
                string(&summary["name"]),
                "web_search" | "run_shell" | "deliver_file" | "humanize_text" | "review"
                    | "share_list" | "share_directory" | "share_search" | "share_read" | "share_download"
            ) && matches!(decoded(content).as_ref(), Value::String(text) if !text.trim().is_empty() && !pending(text)))
            .then_some(false)
        })
}

fn pending(status: &str) -> bool {
    matches!(
        status,
        "running" | "inProgress" | "in_progress" | "pending" | "queued"
    )
}

pub fn receipt_success(content: &Value) -> Option<bool> {
    let raw = decoded(content);
    let result = decoded(raw.get("result").unwrap_or(&raw));
    let job = result.get("job").unwrap_or(&result);
    let mut success = false;
    for (index, data) in [&*raw, &*result, job].into_iter().enumerate() {
        let status = if index == 0 && data.is_string() {
            string(data)
        } else {
            string(&data["status"])
        };
        if pending(status) {
            return None;
        }
        if matches!(
            status,
            "failed"
                | "error"
                | "declined"
                | "denied"
                | "interrupted"
                | "timed_out"
                | "cancelled"
                | "canceled"
        ) || data["error"].is_object()
            || !string(&data["error"]).is_empty()
            || data["isError"] == true
            || data["success"] == false
            || data["allowed"] == false
            || data["exitCode"].as_i64().is_some_and(|code| code != 0)
        {
            return Some(false);
        }
        success |= matches!(status, "completed" | "delivered" | "approved" | "succeeded")
            || data["exitCode"] == 0
            || data["success"] == true
            || data["allowed"] == true
            || (data["provider"].is_string() && data["count"].is_number());
    }
    // Imported Codex receipts only wrap the result after the action finishes.
    (success || (raw.get("result").is_some() && raw["error"] == "")).then_some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn identifies_outcomes_without_treating_empty_results_as_errors() {
        for (receipt, expected) in [
            (json!({"provider":"parallel","count":0}), Some(true)),
            (json!({"exitCode":0}), Some(true)),
            (json!({"exitCode":126}), Some(false)),
            (
                json!({"result":{"status":"completed","exitCode":1},"error":""}),
                Some(false),
            ),
            (json!({"result":null,"error":""}), Some(true)),
            (json!({"result":"failed","error":""}), Some(true)),
            (
                json!({"result":{"job":{"error":"disconnected"}},"error":""}),
                Some(false),
            ),
            (json!({"status":"running"}), None),
            (json!(""), None),
        ] {
            assert_eq!(receipt_success(&receipt), expected, "{receipt}");
        }
        assert_eq!(
            summary_success(&json!({"name":"web_search","content":"Web search is unavailable."})),
            Some(false)
        );
        assert_eq!(
            summary_success(&json!({"name":"unknown","success":true})),
            Some(true)
        );
        assert_eq!(
            summary_success(&json!({"name":"unknown","content":"arbitrary output"})),
            None
        );
    }
}
