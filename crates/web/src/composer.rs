//! Prompt recall is scoped to one editor. Snapshots are taken on the first
//! Up press, never while rendering a transcript or receiving streamed text.
use crate::conversation::valid_id;
use std::collections::HashSet;

pub fn side_question(text: &str) -> Option<&str> {
    text.trim()
        .strip_prefix("/side")
        .filter(|q| q.is_empty() || q.starts_with(char::is_whitespace))
        .map(str::trim)
}

#[cfg(target_arch = "wasm32")]
pub fn slash_prefix(text: &str) -> Option<&str> {
    let tail = text.strip_prefix('/')?;
    (tail.len() <= 24 && tail.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-')).then_some(text)
}

fn draft_key(account: &str, owner: &str) -> Option<String> {
    (valid_id(account) && valid_id(owner))
        .then(|| format!("zentrale:draft:{account}:prompt:{owner}"))
}

#[derive(Default)]
struct History {
    entries: Vec<String>,
    position: usize,
    before: Option<String>,
    loading: bool,
}

impl History {
    fn start<'a>(
        saved: impl Iterator<Item = (&'a str, &'a str)>,
        submitted: impl Iterator<Item = (&'a str, &'a str)>,
        more: bool,
    ) -> Self {
        let saved: Vec<_> = saved.collect();
        let mut seen: HashSet<_> = saved.iter().map(|p| p.0).collect();
        let mut history = Self {
            before: more.then(|| saved.last().map_or("", |p| p.0).to_owned()),
            ..Default::default()
        };
        for (_, text) in submitted.filter(|p| seen.insert(p.0)).chain(saved) {
            history.push(text);
        }
        history
    }

    fn push(&mut self, text: &str) {
        if !text.trim().is_empty() && self.entries.last().is_none_or(|last| last != text) {
            self.entries.push(text.into());
        }
    }

    fn current(&self) -> &str {
        match self.position {
            0 => "",
            i => &self.entries[i - 1],
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::Composer;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recall_combines_pending_and_saved_by_receipt_then_skips_consecutive_repeats() {
        let h = History::start(
            [("m2", "B"), ("m1", "A")].into_iter(),
            [
                ("m4", "A"),
                ("m4", "alternative"),
                ("m3", "B"),
                ("m2", "obsolete"),
                ("m0", "  "),
            ]
            .into_iter(),
            true,
        );
        assert_eq!(h.entries, ["A", "B", "A"]);
        assert_eq!(h.before.as_deref(), Some("m1"));
        assert!(!h.loading);
        assert_eq!(h.current(), "");
    }
    #[test]
    fn private_and_transient_editors_never_get_a_storage_key() {
        for owner in ["", "private/session", "answer/question", "a:b"] {
            assert!(draft_key("account", owner).is_none());
        }
        assert!(draft_key("", "chat").is_none());
        assert_ne!(draft_key("first", "chat"), draft_key("second", "chat"));
        assert_eq!(
            side_question(" \n/side\tsecret\nquestion "),
            Some("secret\nquestion")
        );
        assert_eq!(side_question("/side"), Some(""));
        assert_eq!(side_question("/sidebar"), None);
    }
}
