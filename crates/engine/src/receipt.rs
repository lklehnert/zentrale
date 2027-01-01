//! Durable instructions use the same states in storage, the scheduler and GPUI.
//! Hosts provide the clock and commit each change together with its message.
use crate::attachments::{self, valid_id};

pub const MAX_TEXT: usize = 100_000;
pub const CAPACITY: usize = 100;

/// One pending retry of a model step. Message delivery has its own schedule.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRetry {
    pub reason: String,
    pub attempt: usize,
    pub max_attempts: usize,
    pub delay_seconds: u32,
    pub retry_at_millis: u64,
}

pub fn retry_delays() -> impl ExactSizeIterator<Item = u32> + Clone {
    (2_u8..=10).map(|shift| 1 << shift)
}

pub fn admit(id: &str, mode: &str, text: &str, files: usize) -> Result<&'static str, &'static str> {
    if !valid_id(id) || text.len() > MAX_TEXT || (files == 0 && text.trim().is_empty()) {
        return Err("instruction must contain 1-100000 bytes and a valid receipt ID");
    }
    match mode {
        "steer" => Ok("pending"),
        "queue" => Ok("queued"),
        _ => Err("input mode must be steer or queue"),
    }
}

/// One temporary socket can buffer at most 16 inputs and 25 MiB of
/// attachment data. The file remains with the host for the life of the turn.
pub fn admit_private(
    id: &str,
    text: &str,
    name: &str,
    size: i64,
    queued: usize,
    bytes: i64,
) -> bool {
    queued < 16
        && id.len() <= 80
        && (size >= 0 || !text.trim().is_empty())
        && text.len() <= 64_000
        && match size {
            -1 => name.is_empty(),
            0..=attachments::MAX_FILE => {
                (0..=attachments::MAX_FILE - size).contains(&bytes)
                    && attachments::filename(name).is_some()
            }
            _ => false,
        }
}

pub fn validate_answer(status: &str, text: &str) -> Result<(), &'static str> {
    match status {
        "answered" if text.trim().is_empty() => Err("answer is required"),
        "answered" | "dismissed" | "withdrawn" => {
            if text.len() > MAX_TEXT || text.contains('\0') {
                Err("answer must contain at most 100000 bytes without NUL")
            } else {
                Ok(())
            }
        }
        _ => Err("invalid question state"),
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    Deliver,
    Steer,
    Rejected,
    Complete,
    Interrupt,
    Pause,
    Block,
    Resume,
    Cancel,
    CancelGoal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Receipt<'a> {
    pub status: &'a str,
    pub delivered: bool,
    pub awaiting: bool,
}

impl<'a> Receipt<'a> {
    pub fn waiting(self) -> bool {
        !self.delivered && matches!(self.status, "pending" | "queued" | "blocked" | "paused")
    }

    /// None means no write. In particular a retry cannot re-open a terminal
    /// receipt, turn an undelivered queue entry into a steer, or re-send
    /// something that may already be in the model's history.
    pub fn change(self, event: Event) -> Option<Receipt<'static>> {
        use Event::*;
        let mut next = Receipt {
            delivered: self.delivered,
            awaiting: self.awaiting,
            status: "",
        };
        next.status = match (event, self.status) {
            (Deliver, "pending" | "queued") | (Steer, "pending") if !self.delivered => {
                next.delivered = true;
                next.awaiting = event == Deliver;
                "active"
            }
            (Rejected, "active") if !self.awaiting => {
                next.delivered = false;
                "pending"
            }
            (Complete, "active") => "completed",
            (Interrupt, "active") if !self.awaiting => "cancelled",
            (Pause, "pending" | "active") => "paused",
            (Block, "pending" | "active") => "blocked",
            (Resume, "paused" | "blocked") => {
                if self.delivered {
                    "active"
                } else {
                    "pending"
                }
            }
            (Cancel, _) if self.waiting() => "cancelled",
            (CancelGoal, "active" | "paused" | "blocked") => "cancelled",
            _ => return None,
        };
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::{Event::*, *};
    #[test]
    fn temporary_budget_includes_queued_bytes() {
        let max = attachments::MAX_FILE;
        assert!(admit_private("", &"ü".repeat(32_000), "", -1, 15, max));
        assert!(admit_private("id", "ok", "a.txt", 7, 1, max - 7));
        assert!(!admit_private("id", "ok", "a.txt", 7, 1, max - 6));
        assert!(!admit_private("id", "ok", "../a", 7, 1, 0));
        assert!(!admit_private("id", "ok", "", -1, 16, 0));
        assert!(admit_private("id", "", "a.txt", 7, 0, 0));
        assert!(!admit_private("id", "  ", "", -1, 0, 0));
    }

    #[test]
    fn admission_is_bounded_in_bytes_and_allows_file_only_messages() {
        assert_eq!(admit("id", "queue", "", 1), Ok("queued"));
        assert_eq!(
            admit("id", "steer", &"ä".repeat(MAX_TEXT / 2), 0),
            Ok("pending")
        );
        assert!(admit("id", "steer", &"ä".repeat(MAX_TEXT / 2 + 1), 0).is_err());
        assert!(admit("id", "steer", "\u{2003}", 0).is_err());
        assert!(admit("id", "later", "prompt", 0).is_err());
        assert!(admit("../id", "queue", "prompt", 0).is_err());
        assert!(validate_answer("answered", " ").is_err());
        assert!(validate_answer("dismissed", "").is_ok());
        assert!(validate_answer("answered", "a\0b").is_err());
        assert!(validate_answer("open", "a").is_err());
    }

    #[test]
    fn before_and_after_dispatch_are_distinct_on_restart() {
        let pending = Receipt {
            status: "pending",
            ..Default::default()
        };
        let queued = Receipt {
            status: "queued",
            ..Default::default()
        };
        assert_eq!(queued.change(Steer), None);
        assert_eq!(queued.change(Block), None);
        assert_eq!(queued.change(Pause), None);
        let prepared = queued.change(Deliver).unwrap();
        assert_eq!(prepared.change(Interrupt), None);
        let sent = pending.change(Steer).unwrap();
        assert_eq!(sent.change(Rejected), Some(pending));
        assert_eq!(sent.change(Interrupt).unwrap().status, "cancelled");
        for state in [pending, prepared, sent] {
            for event in [Block, Pause] {
                let parked = state.change(event).unwrap();
                assert_eq!(parked.change(Resume), Some(state));
                assert_eq!(parked.change(Cancel).is_some(), state == pending);
            }
        }
        for state in [
            sent.change(Complete).unwrap(),
            queued.change(Cancel).unwrap(),
        ] {
            for event in [
                Deliver, Steer, Rejected, Complete, Interrupt, Pause, Block, Resume, Cancel,
                CancelGoal,
            ] {
                assert_eq!(state.change(event), None);
            }
        }
    }
}
