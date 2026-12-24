//! PTY session shared by both browser clients. The server persists input
//! receipts by session and sequence, so only unconfirmed frames are replayed.
use serde_json::{Value, json};
use std::collections::VecDeque;
#[cfg(target_arch = "wasm32")]
mod socket;

const WINDOW: usize = 8;
const MAX_PENDING: usize = 1024 * 1024;
const INTERVAL: f64 = 25_000.;
const INVALID: &str = "Ungültige Antwort der Terminal-Verbindung.";
const LOST: &str = "Terminal-Verbindung wurde unerwartet unterbrochen.";

#[derive(Default)]
pub struct Terminal {
    pending: VecDeque<String>,
    bytes: usize,
    confirmed: u64,
    sent: usize,
    opened: bool,
    established: bool,
    ready: bool,
    disconnected: Option<f64>,
    delay: u32,
    reply: f64,
    checked: f64,
    offset: u64,
}

impl Terminal {
    pub fn begin() -> Self {
        Self {
            delay: 500,
            ..Self::default()
        }
    }
    pub fn opened(&mut self, now: f64) {
        self.opened = true;
        self.reply = now;
        self.checked = now;
    }
    pub fn probe(&mut self, now: f64, paused: bool) -> bool {
        if paused || now - self.checked > 2. * INTERVAL {
            self.reply = now
        }
        self.checked = now;
        now - self.reply < 3. * INTERVAL
    }
    pub fn reconnect(&mut self, now: f64) -> u32 {
        self.ready = false;
        if !self.opened || now - *self.disconnected.get_or_insert(now) >= 840_000. {
            return 0;
        }
        let delay = self.delay;
        self.delay = (delay * 2).min(5000);
        delay
    }
    pub fn cursor(&self) -> u64 {
        self.offset
    }
    pub fn output(&mut self, bytes: usize) {
        self.offset = self.offset.saturating_add(bytes as u64)
    }
    pub fn input(&mut self, data: &str) -> bool {
        !self.established || self.push(json!({"type":"input","encoding":"base64","data":data}))
    }
    pub fn resize(&mut self, cols: u32, rows: u32) -> bool {
        !self.ready
            || self.push(json!({"type":"resize","cols":cols.clamp(2,500),"rows":rows.clamp(2,300)}))
    }
    pub fn take(&mut self) -> Option<String> {
        if !self.ready || self.sent >= WINDOW {
            return None;
        }
        let frame = self.pending.get(self.sent)?.clone();
        self.sent += 1;
        Some(frame)
    }
    // Return only transitions which require a UI change.
    pub fn receive(&mut self, raw: &str, now: f64) -> Option<(&'static str, String)> {
        let invalid = || Some(("error", INVALID.into()));
        let Ok(msg) = serde_json::from_str::<Value>(raw) else {
            return invalid();
        };
        match msg["type"].as_str()? {
            "pong" => self.reply = now,
            "ack" => {
                if !msg["sequence"].as_u64().is_some_and(|seq| self.ack(seq)) {
                    return invalid();
                }
            }
            "status" if !self.ready => {
                let phase = msg["status"].as_str()?;
                if phase != "ready" {
                    return Some(("phase", phase.into()));
                }
                self.ready = true;
                self.established = true;
                self.disconnected = None;
                self.delay = 500;
                self.sent = 0;
                return Some(("ready", String::new()));
            }
            "error" => {
                return Some((
                    "error",
                    msg["message"]
                        .as_str()
                        .unwrap_or("Terminal-Verbindung fehlgeschlagen.")
                        .into(),
                ));
            }
            "exit" => {
                return Some(match msg["code"].as_i64() {
                    Some(code) => ("closed", code.to_string()),
                    None => ("error", LOST.into()),
                });
            }
            _ => {}
        }
        None
    }
    fn push(&mut self, mut frame: Value) -> bool {
        let Some(seq) = self.confirmed.checked_add(self.pending.len() as u64 + 1) else {
            return false;
        };
        frame["sequence"] = seq.into();
        let data = frame.to_string();
        if self.bytes + data.len() > MAX_PENDING {
            return false;
        }
        self.bytes += data.len();
        self.pending.push_back(data);
        true
    }
    fn ack(&mut self, seq: u64) -> bool {
        let count = seq.saturating_sub(self.confirmed);
        if count > self.sent as u64 {
            return false;
        }
        for _ in 0..count {
            self.bytes -= self.pending.pop_front().unwrap().len();
            self.sent -= 1;
            self.confirmed += 1;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn drain(t: &mut Terminal) -> Vec<u64> {
        std::iter::from_fn(|| t.take())
            .map(|raw| {
                serde_json::from_str::<Value>(&raw).unwrap()["sequence"]
                    .as_u64()
                    .unwrap()
            })
            .collect()
    }
    const READY: &str = r#"{"type":"status","status":"ready"}"#;
    #[test]
    fn large_paste_reconnect_and_cumulative_receipts() {
        let mut t = Terminal::begin();
        assert!(t.input("ignored during startup"));
        t.opened(0.);
        assert_eq!(t.receive(READY, 1.), Some(("ready", String::new())));
        t.output(15);
        for _ in 0..42 {
            assert!(t.input(&"A".repeat(21848)))
        }
        assert!(!t.input(&"A".repeat(MAX_PENDING)));
        assert_eq!(drain(&mut t), (1..=8).collect::<Vec<_>>());
        assert!(!t.ack(9));
        assert!(t.ack(6));
        assert_eq!(t.reconnect(10.), 500);
        assert!(drain(&mut t).is_empty());
        assert_eq!(t.reconnect(510.), 1000);
        t.opened(1510.);
        assert_eq!(t.cursor(), 15);
        t.receive(READY, 1511.);
        let mut sent = drain(&mut t);
        assert_eq!(sent, (7..=14).collect::<Vec<_>>());
        t.receive(READY, 1512.);
        assert!(drain(&mut t).is_empty());
        for seq in 7..=42 {
            assert!(t.ack(seq));
            sent.extend(drain(&mut t))
        }
        assert_eq!(sent, (7..=42).collect::<Vec<_>>());
        assert_eq!(t.bytes, 0);
        assert!(t.resize(80, 24));
        assert_eq!(drain(&mut t), [43]);
        assert_eq!(t.reconnect(2000.), 500);
        assert_eq!(t.reconnect(842000.), 0);
    }
    #[test]
    fn silent_socket_detected_after_three_intervals_except_when_suspended() {
        let mut t = Terminal::begin();
        assert_eq!(t.reconnect(0.), 0);
        t.opened(0.);
        for n in 1..=3 {
            assert_eq!(t.probe(n as f64 * INTERVAL, false), n != 3)
        }
        for n in 30..=33 {
            assert_eq!(t.probe(n as f64 * INTERVAL, false), n != 33)
        }
        for n in 34..=50 {
            assert!(t.probe(n as f64 * INTERVAL, true))
        }
        for n in 51..=62 {
            let now = n as f64 * INTERVAL;
            assert!(t.probe(now, false));
            t.receive(r#"{"type":"pong"}"#, now);
        }
        for ack in ["-1", "1.5", "null", "1", "4294967296"] {
            assert!(
                t.receive(&format!(r#"{{"type":"ack","sequence":{ack}}}"#), 0.)
                    .is_some_and(|(kind, _)| kind == "error")
            );
        }
    }
}
