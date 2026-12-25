//! One durable objective per conversation. A native thread may be replaced
//! while the user's instructions and local stop request remain authoritative.
pub fn terminal(status: &str) -> bool {
    matches!(status, "cancelled" | "complete" | "superseded")
}

pub fn resumable(status: &str) -> bool {
    matches!(status, "active" | "paused" | "blocked")
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::collections::HashSet;

    pub fn id(thread: &str, created: i64, objective: &str) -> String {
        let hash = Sha256::digest(objective.as_bytes());
        let prefix = u64::from_be_bytes(hash[..8].try_into().unwrap());
        format!("codex-goal:{thread}:{created}:{prefix:016x}")
    }

    /// The caller commits both snapshots with the corresponding inbox changes
    /// under the conversation lock. Null means no write and no notification.
    pub fn change(
        mut goal: Value,
        event: &str,
        arg: Value,
        now: &str,
    ) -> Result<Value, &'static str> {
        let state = goal["status"].as_str().unwrap_or_default();
        let same_target = arg["expected"]
            .as_str()
            .filter(|s| !s.is_empty())
            .is_none_or(|id| goal["id"] == id);
        if !same_target || event == "cancel" && arg["expected"] != goal["id"] {
            return Err("goal changed; reload before acting");
        }
        let mut clear_request = true;
        match event {
            "native" => {
                if goal["id"] != arg["id"] {
                    // New native thread after a restart. Carry forward only
                    // the sources of the same, still active objective.
                    let sources = if state == "active" && goal["objective"] == arg["objective"] {
                        goal["sourceInputIds"].take()
                    } else {
                        arg["sources"].clone()
                    };
                    goal = json!({"id":arg["id"], "agentId":arg["agent"], "origin":"agent",
                        "objective":arg["objective"],"sourceInputIds":sources,"createdAt":arg["createdAt"]});
                } else if super::terminal(state)
                    || (goal["status"] == arg["status"]
                        && goal["objective"] == arg["objective"]
                        && goal["codexResumeRequested"] != true)
                {
                    return Ok(Value::Null);
                }
                goal["status"] = arg["status"].clone();
                goal["reason"] = json!("");
                goal["codexResumeRequested"] = json!(false);
                clear_request = false;
            }
            "input" if state == "active" => {
                let mut seen = HashSet::new();
                let ids: Vec<_> = [&goal["sourceInputIds"], &arg]
                    .into_iter()
                    .filter_map(Value::as_array)
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty() && seen.insert(*s))
                    .collect();
                goal["sourceInputIds"] = json!(ids);
            }
            "resume" if matches!(state, "blocked" | "paused") => {
                goal["codexResumeRequested"] = json!(goal["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("codex-goal:")));
                goal["status"] = json!("active");
                goal["reason"] = json!("");
            }
            "pause" if state == "active" => {
                goal["status"] = json!("paused");
                goal["reason"] = json!("Paused by the user");
            }
            "cancel" if state == "cancelled" => return Ok(Value::Null),
            "cancel" if state == "complete" => return Err("a completed goal cannot be cancelled"),
            "cancel" if state == "superseded" => return Err("goal changed; reload before acting"),
            "cancel" if arg["running"] == true => {
                return Err("pause the agent before cancelling its goal")
            }
            "cancel" if !goal.is_null() => {
                goal["status"] = json!("cancelled");
                goal["reason"] = json!("Cancelled by the user");
            }
            "pause" | "resume"
                if arg["expected"].as_str().is_some_and(|id| !id.is_empty())
                    && (event == "pause" || !super::resumable(state)) =>
            {
                return Err("goal changed; reload before acting")
            }
            "pause" | "resume" | "input" => return Ok(Value::Null),
            _ => return Err("invalid goal action"),
        }
        if clear_request {
            for field in ["requestedStatus", "requestReason", "requestedBlocker"] {
                goal[field] = json!("");
            }
            if matches!(event, "input" | "resume") {
                goal["blocker"] = json!("");
                goal["blockedAttempts"] = json!(0);
            } else {
                goal["codexResumeRequested"] = json!(false);
            }
        }
        goal["revision"] = json!(goal["revision"]
            .as_i64()
            .unwrap_or_default()
            .checked_add(1)
            .ok_or("invalid goal revision")?);
        goal["updatedAt"] = json!(now);
        Ok(goal)
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::{change, id};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn stable_identity_and_recovery() {
        assert_eq!(
            id("thread", 12, "abc"),
            "codex-goal:thread:12:ba7816bf8f01cfea"
        );
        let initial = json!({"id":"old","status":"active","objective":"paper","sourceInputIds":["1"],"requestedStatus":"complete","blockedAttempts":2});
        let delivered = change(initial, "input", json!(["1", "2", "2", "3"]), "a").unwrap();
        assert_eq!(delivered["sourceInputIds"], json!(["1", "2", "3"]));
        assert_eq!(delivered["requestedStatus"], "");
        assert_eq!(delivered["blockedAttempts"], 0);
        let mut update =
            json!({"id":"new","agent":"a","objective":"paper","status":"active","sources":["3"]});
        let goal = change(delivered, "native", update.clone(), "b").unwrap();
        assert_eq!(goal["sourceInputIds"], json!(["1", "2", "3"]));
        assert_eq!(
            change(goal.clone(), "native", update.clone(), "b"),
            Ok(Value::Null)
        );
        update["id"] = json!("other");
        update["objective"] = json!("different");
        assert_eq!(
            change(goal, "native", update, "c").unwrap()["sourceInputIds"],
            json!(["3"])
        );
    }

    #[test]
    fn goal_controls_are_bound_to_the_displayed_task() {
        let goal =
            json!({"id":"codex-goal:g","status":"active","evidence":"verified","revision":2});
        for action in ["pause", "resume", "cancel"] {
            assert!(change(goal.clone(), action, json!({"expected":"other"}), "now").is_err());
        }
        let target = json!({"expected":goal["id"]});
        let paused = change(goal, "pause", target.clone(), "a").unwrap();
        let resumed = change(paused, "resume", target.clone(), "b").unwrap();
        assert_eq!(resumed["reason"], "");
        assert_eq!(resumed["revision"], 4);
        assert_eq!(resumed["codexResumeRequested"], true);
        let cancelled = change(resumed, "cancel", target.clone(), "c").unwrap();
        assert_eq!(cancelled["evidence"], "verified");
        assert_eq!(cancelled["codexResumeRequested"], false);
        assert!(change(cancelled.clone(), "resume", target, "d").is_err());
        assert_eq!(
            change(
                cancelled,
                "native",
                json!({"id":"codex-goal:g","status":"active"}),
                "e"
            ),
            Ok(Value::Null)
        );
    }
}
