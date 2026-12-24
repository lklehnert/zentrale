//! Conversation scheduling. The host owns the transaction, clock and effects.
//! Inputs are facts about saved work. Neither the conversation kind nor an
//! error message participates in scheduling.

#[derive(Debug, PartialEq, Eq)]
#[repr(C)]
pub enum Delivery {
    Idle,
    Pending,
    Queued,
}

/// Steers can join a turn. Only an idle conversation takes a queued input.
#[no_mangle]
pub extern "C" fn zentrale_delivery(pending: bool, active: bool, queued: bool) -> Delivery {
    match (pending, active, queued) {
        (true, _, _) => Delivery::Pending,
        (false, false, true) => Delivery::Queued,
        _ => Delivery::Idle,
    }
}

#[derive(Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Recovery {
    pub continuation: bool,
    pub delay_seconds: u32,
}

/// Zero delay parks the work for manual resumption. Never resubmit a receipt
/// already consumed by the worker, even on the last automatic attempt.
#[no_mangle]
pub extern "C" fn zentrale_recovery(
    attempt: u32,
    undelivered: bool,
    interrupted: bool,
    active_goal: bool,
) -> Recovery {
    let continuation = !undelivered && (interrupted || active_goal);
    let delay_seconds = if undelivered || continuation {
        [1, 5, 10, 30, 90, 300]
            .get(attempt as usize)
            .copied()
            .unwrap_or(0)
    } else {
        0
    };
    Recovery {
        continuation,
        delay_seconds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steer_preempts_queue_without_starting_two_turns() {
        use Delivery::*;
        assert_eq!(zentrale_delivery(true, true, true), Pending);
        assert_eq!(zentrale_delivery(false, true, true), Idle);
        assert_eq!(zentrale_delivery(false, false, true), Queued);
        assert_eq!(zentrale_delivery(false, false, false), Idle);
    }

    #[test]
    fn retry_never_duplicates_a_receipt_or_drops_a_goal() {
        for attempt in 0..=6 {
            let delay = zentrale_recovery(attempt, true, false, false).delay_seconds;
            assert_eq!(delay == 0, attempt == 6);
            for undelivered in [false, true] {
                for interrupted in [false, true] {
                    for goal in [false, true] {
                        let plan = zentrale_recovery(attempt, undelivered, interrupted, goal);
                        assert_eq!(plan.continuation, !undelivered && (interrupted || goal));
                        assert_eq!(
                            plan.delay_seconds,
                            if undelivered || interrupted || goal {
                                delay
                            } else {
                                0
                            }
                        );
                    }
                }
            }
        }
    }
}
