//! Only regular, idempotent submissions enter this queue. Uploads must
//! already have a server receipt. Neither private frames nor file bytes fit.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use zentrale_engine::{
    attachments::{MAX_FILES, valid_id},
    receipt,
};

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Sending,
    Unconfirmed,
    Failed,
    Accepted,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outgoing {
    pub id: String,
    pub agent_id: String,
    pub text: String,
    pub mode: String,
    #[serde(default)]
    pub attachments: Vec<Value>,
    pub status: Status,
    #[serde(default)]
    pub error: String,
    #[serde(skip)]
    attempt: usize,
}

impl Outgoing {
    fn check(&self) -> Result<(), &'static str> {
        if !valid_id(&self.agent_id)
            || self.attachments.len() > MAX_FILES
            || self
                .attachments
                .iter()
                .any(|a| !a["id"].as_str().is_some_and(valid_id))
        {
            return Err("invalid submission target or attachment");
        }
        receipt::admit(&self.id, &self.mode, &self.text, self.attachments.len()).map(|_| ())
    }

    fn variables(&self) -> Value {
        let ids: Vec<_> = self.attachments.iter().map(|a| &a["id"]).collect();
        json!({"agentId":self.agent_id,"id":self.id,"mode":self.mode,"text":self.text,"attachmentIds":ids})
    }

    fn confirmed(&self, receipt: &Value) -> bool {
        receipt["id"] == self.id && receipt["agentId"] == self.agent_id
    }

    pub fn retryable(&self) -> bool {
        matches!(self.status, Status::Failed | Status::Unconfirmed)
    }
}

// The previous browser already saved this array. Isolate malformed entries
// so a corrupt row cannot discard the remaining unsent messages.
fn restore(raw: &str) -> Vec<Outgoing> {
    let mut ids = HashSet::new();
    serde_json::from_str::<Vec<Value>>(raw)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| serde_json::from_value::<Outgoing>(row).ok())
        .filter(|item| {
            item.status != Status::Accepted && item.check().is_ok() && ids.insert(item.id.clone())
        })
        .map(|mut item| {
            if item.status == Status::Sending {
                item.status = Status::Unconfirmed
            }
            item
        })
        .collect()
}

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::{Outbox, SUBMIT, Update};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_keeps_mode_files_and_receipt_and_does_not_replay_rejections() {
        let item = json!({"id":"first","agentId":"chat","status":"sending","text":"test","mode":"queue","attachments":[{"id":"a","name":"pic"}]});
        let mut saved = vec![Value::Null, item.clone(), item.clone()];
        for (field, v) in [
            ("agentId", "private/ephemeral"),
            ("mode", "delete"),
            ("status", "accepted"),
            ("status", "failed"),
        ] {
            let mut other = item.clone();
            other["id"] = json!(v);
            other[field] = json!(v);
            saved.push(other);
        }
        let items = restore(&serde_json::to_string(&saved).unwrap());
        assert_eq!(items.len(), 2);
        let first = &items[0];
        assert_eq!(first.status, Status::Unconfirmed);
        assert!(first.retryable());
        assert_eq!(first.attempt, 0);
        assert_eq!(
            first.variables(),
            json!({"id":"first","agentId":"chat","text":"test","mode":"queue","attachmentIds":["a"]})
        );
        assert_eq!(items[1].status, Status::Failed);
        for (id, agent, expected) in [
            ("first", "chat", true),
            ("first", "other", false),
            ("second", "chat", false),
        ] {
            assert_eq!(first.confirmed(&json!({"id":id,"agentId":agent})), expected);
        }
    }
}
