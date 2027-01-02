//! A side question belongs to one open socket. No reconnect, replay, or
//! fallback to the main conversation. The final message replaces all deltas.
use serde_json::{Value, json};
#[derive(Default)]
pub struct Question {
    pub id: String,
    pub text: String,
    pub answer: String,
    pub model_name: String,
    pub provider_brand: String,
    pub duration_millis: Option<u64>,
    pub formatted: std::cell::OnceCell<Vec<crate::markdown::Block>>,
}
#[derive(Default)]
pub struct History {
    pub entries: Vec<Question>,
    pub ready: bool,
    pub closed: bool,
    pub busy: bool,
    pub can_retry: bool,
    pub error: String,
    pub reasoning_preview: String,
    pub retry: Option<zentrale_engine::receipt::ModelRetry>,
    model_name: String,
    provider_brand: String,
}

impl History {
    pub fn ask(&mut self, text: &str, send: impl FnOnce(&str) -> bool) -> bool {
        if !self.ready || self.busy || self.closed || text.trim().is_empty() {
            return false;
        }
        if text.len() > 16000 {
            self.error = "Die Nebenfrage darf höchstens 16000 Bytes lang sein.".into();
            return false;
        }
        let id = format!("q{:010}", self.entries.len() + 1);
        if !send(&json!({"type":"question","id":id,"text":text}).to_string()) {
            self.close();
            return false;
        }
        self.entries.push(Question {
            id,
            text: text.into(),
            model_name: self.model_name.clone(),
            provider_brand: self.provider_brand.clone(),
            ..Default::default()
        });
        self.error.clear();
        self.can_retry = false;
        self.busy = true;
        true
    }

    pub fn retry_last(&mut self, send: impl FnOnce(&str) -> bool) {
        let Some(q) = self
            .entries
            .last()
            .filter(|_| self.can_retry && !self.busy && !self.closed)
        else {
            return;
        };
        if !send(&json!({"type":"retry","id":q.id}).to_string()) {
            self.close();
            return;
        }
        self.error.clear();
        self.can_retry = false;
        self.busy = true;
    }

    pub fn receive(&mut self, frame: Value) {
        if self.closed {
            return;
        }
        let kind = frame["type"].as_str().unwrap_or_default();
        if kind == "ready" {
            if frame["readOnly"] == true {
                self.model_name = frame["modelName"].as_str().unwrap_or_default().into();
                self.provider_brand = frame["providerBrand"].as_str().unwrap_or_default().into();
                self.ready = true;
            } else {
                self.invalid();
            }
            return;
        }
        if kind == "error" && frame["id"].is_null() {
            self.error = frame["error"]
                .as_str()
                .unwrap_or("Nebenfrage fehlgeschlagen.")
                .into();
            self.close();
            return;
        }
        let Some(q) = self
            .entries
            .last_mut()
            .filter(|q| self.busy && frame["id"] == q.id)
        else {
            return;
        };
        self.retry = frame
            .get("retry")
            .and_then(|info| serde_json::from_value(info.clone()).ok());
        let text = frame["text"].as_str().unwrap_or_default();
        if kind == "reasoning_preview" {
            if q.answer.is_empty() {
                self.reasoning_preview = text.to_owned();
            }
            return;
        }
        self.reasoning_preview.clear();
        if kind == "error" {
            self.can_retry = frame["retryable"] == true;
            self.busy = false;
            q.answer.clear();
            q.formatted.take();
            self.error = frame["error"]
                .as_str()
                .unwrap_or("Nebenfrage fehlgeschlagen.")
                .into();
            return;
        }
        let delta = kind == "delta";
        if (!delta && !matches!(kind, "reset" | "done"))
            || text.len() + (if delta { q.answer.len() } else { 0 }) > 48000
        {
            self.invalid();
            return;
        }
        if !delta {
            q.answer.clear()
        }
        q.formatted.take();
        q.answer.push_str(text);
        self.busy = kind != "done";
        if !self.busy {
            q.duration_millis = frame["durationMillis"].as_u64();
        }
    }

    pub fn invalid(&mut self) {
        self.error = "Ungültige Antwort der Nebenunterhaltung.".into();
        self.close();
    }

    pub fn close(&mut self) {
        self.can_retry = false;
        self.retry = None;
        self.reasoning_preview.clear();
        if self.busy
            && let Some(q) = self.entries.last_mut()
        {
            q.answer.clear();
            q.formatted.take();
        }
        self.busy = false;
        self.ready = false;
        self.closed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn require_read_only_before_sending() {
        let mut h = History::default();
        h.receive(json!({"type":"ready"}));
        h.receive(json!({"type":"ready","readOnly":true}));
        assert!(h.closed);
        assert!(!h.ask("never", |_| panic!()));
    }
    #[test]
    fn retry_reuses_the_failed_question_once() {
        let mut h = History::default();
        h.receive(json!({"type":"ready","readOnly":true}));
        assert!(h.ask("test", |_| true));
        let id = h.entries[0].id.clone();
        h.receive(json!({"type":"error","id":id,"retryable":true,"error":"denied"}));
        assert!(h.can_retry);
        h.retry_last(|frame| {
            assert_eq!(
                serde_json::from_str::<Value>(frame).unwrap(),
                json!({"type":"retry","id":id})
            );
            true
        });
        h.retry_last(|_| panic!());
        assert!(h.busy && !h.can_retry && h.error.is_empty());
        h.receive(json!({"type":"done","id":id,"text":"ok"}));
        assert_eq!(h.entries.len(), 1);
        assert_eq!(h.entries[0].answer, "ok");
    }

    #[test]
    fn only_a_matching_final_answer_survives() {
        let mut h = History::default();
        assert!(!h.ask("early", |_| panic!()));
        h.receive(json!({"type":"ready","readOnly":true,"modelName":"Side model","providerBrand":"openai"}));
        assert!(!h.ask(&"🪴".repeat(4001), |_| panic!()));
        assert!(h.ask("question", |_| true));
        assert_eq!(h.entries[0].text, "question");
        let id = h.entries[0].id.clone();
        h.receive(json!({"type":"reasoning_preview","id":id,"text":"Thinking preview"}));
        assert_eq!(h.reasoning_preview, "Thinking preview");
        h.receive(json!({"type":"delta","id":id,"text":"preview"}));
        assert!(h.reasoning_preview.is_empty());
        h.receive(json!({"type":"done","id":"other","text":"late"}));
        assert_eq!(h.entries[0].answer, "preview");
        h.entries[0].formatted.set(Vec::new()).unwrap();
        assert!(!h.ask("duplicate", |_| panic!()));
        h.receive(json!({"type":"reset","id":id,"text":"","retry":{"reason":"Timeout","attempt":2,"maxAttempts":3,"delaySeconds":4,"retryAtMillis":5000}}));
        assert_eq!(h.retry.as_ref().unwrap().delay_seconds, 4);
        h.receive(json!({"type":"reset","id":id,"text":""}));
        assert!(h.retry.is_none());
        assert!(h.entries[0].answer.is_empty());
        assert!(h.entries[0].formatted.get().is_none());
        h.receive(json!({"type":"done","id":id,"text":"confirmed","durationMillis":2700}));
        h.receive(json!({"type":"delta","id":id,"text":"late"}));
        assert!(h.ask("next", |_| true));
        let id = h.entries[1].id.clone();
        h.receive(json!({"type":"delta","id":id,"text":"unconfirmed"}));
        h.close();
        h.receive(json!({"type":"ready","readOnly":true}));
        assert!(!h.ask("replay", |_| panic!()));
        assert_eq!(h.entries[0].answer, "confirmed");
        assert_eq!(h.entries[0].model_name, "Side model");
        assert_eq!(h.entries[0].provider_brand, "openai");
        assert_eq!(h.entries[0].duration_millis, Some(2700));
        assert!(h.entries[1].answer.is_empty());
        assert_eq!(h.entries[1].duration_millis, None);
    }
}
