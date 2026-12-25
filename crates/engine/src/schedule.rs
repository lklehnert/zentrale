#[derive(Default, Clone, Copy)]
#[repr(C)]
pub struct Inbox {
    pub pending: bool,
    pub queued: bool,
    pub awaiting_dispatch: bool,
    pub dispatched: bool,
}

#[derive(Debug, PartialEq, Eq)]
#[repr(C)]
pub enum Delivery {
    Idle,
    Pending,
    Queued,
}

impl Inbox {
    // The host iterates in persistent order. Collect all steering inputs and
    // retain only the oldest queued input until we see the complete snapshot.
    pub fn observe(&mut self, status: &str, awaiting: bool) -> Delivery {
        match status {
            "pending" => {
                self.pending = true;
                Delivery::Pending
            }
            "queued" if !self.queued => {
                self.queued = true;
                Delivery::Queued
            }
            "active" => {
                self.awaiting_dispatch |= awaiting;
                self.dispatched |= !awaiting;
                Delivery::Idle
            }
            _ => Delivery::Idle,
        }
    }
}

#[derive(Debug)]
#[repr(C)]
pub struct Plan {
    pub delivery: Delivery,
    pub resume: bool,
    pub continuation: bool,
    pub delay_seconds: u32,
}

/// Compute both normal delivery and recovery from the same receipt snapshot.
/// A new instruction takes precedence over an implicit continuation. A queue
/// entry waits behind interrupted work. An acknowledged stop blocks recovery
/// before the host calls this function. A stale stopped status can only be
/// superseded by an accepted instruction, never by a queue alone.
#[no_mangle]
pub extern "C" fn zentrale_schedule(
    inbox: Inbox,
    unfinished: bool,
    stopped: bool,
    attempt: u32,
) -> Plan {
    let active = inbox.awaiting_dispatch || inbox.dispatched;
    let delivery = if inbox.pending {
        Delivery::Pending
    } else if inbox.queued && !active && !stopped && !unfinished {
        Delivery::Queued
    } else {
        Delivery::Idle
    };

    let ready = inbox.pending || inbox.awaiting_dispatch;
    let continuation = !ready && !stopped && (inbox.dispatched || unfinished);
    let resume = ready || continuation || delivery == Delivery::Queued;
    // At exhaustion, retain the receipt so the user can resume it manually.
    let delay_seconds = if ready || continuation {
        crate::receipt::RETRY_SECONDS
            .get(attempt as usize)
            .copied()
            .unwrap_or(0)
    } else {
        0
    };
    Plan {
        delivery,
        resume,
        continuation,
        delay_seconds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steers_preempt_recovery_and_the_queue() {
        let queued = Inbox {
            queued: true,
            ..Inbox::default()
        };
        let interrupted = Inbox {
            dispatched: true,
            ..queued
        };
        let steer = Inbox {
            pending: true,
            ..interrupted
        };
        assert_eq!(
            zentrale_schedule(queued, false, false, 0).delivery,
            Delivery::Queued
        );
        assert!(!zentrale_schedule(queued, false, true, 0).resume);
        for (inbox, lost_worker) in [(interrupted, false), (queued, true)] {
            let plan = zentrale_schedule(inbox, lost_worker, false, 0);
            assert_eq!(plan.delivery, Delivery::Idle);
            assert!(plan.resume && plan.continuation);
        }
        let plan = zentrale_schedule(steer, true, false, 0);
        assert_eq!(plan.delivery, Delivery::Pending);
        assert!(plan.resume && !plan.continuation);
    }

    #[test]
    fn recovery_never_duplicates_a_receipt_or_drops_a_goal() {
        for (attempt, delay) in [1, 5, 10, 30, 90, 300, 0, 0].into_iter().enumerate() {
            for awaiting_dispatch in [false, true] {
                for dispatched in [false, true] {
                    for goal in [false, true] {
                        let inbox = Inbox {
                            awaiting_dispatch,
                            dispatched,
                            ..Inbox::default()
                        };
                        let plan = zentrale_schedule(inbox, goal, false, attempt as u32);
                        assert_eq!(
                            plan.continuation,
                            !awaiting_dispatch && (dispatched || goal)
                        );
                        assert_eq!(plan.resume, awaiting_dispatch || dispatched || goal);
                        assert_eq!(plan.delay_seconds, if plan.resume { delay } else { 0 });
                    }
                }
            }
        }
    }
}
