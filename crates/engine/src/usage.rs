//! Prices are per million tokens. The same tariff drives reservations and
//! settlement. A long cache write is a subset of the writes, themselves input.
use crate::transport::Text;
use serde_json::{json, Value};

pub fn queries() -> Value {
    let source = "SELECT id,parent_id,data,created_at FROM usage_ledger";
    let range = "WHERE kind='usage' AND created_at>=:from_day AND created_at<:to_day";
    let query = |window: String, result: &str| {
        format!(
            "WITH usage_window AS ({window}), attributed AS ({})\n{result}",
            include_str!("usage/attributed.sql")
        )
    };
    let report = include_str!("usage/report.sql");
    let account = |condition: &str| {
        format!("{source} INDEXED BY account_usage_day {range} AND billed_to {condition}")
    };
    json!({
        "save":include_str!("usage/save.sql"),"summary":include_str!("usage/summary.sql"),
        "report":query(format!("{source} {range}"),report),
        "shared":query(format!("{source} INDEXED BY resource_usage_provider_day {range} AND provider_id IN
            (SELECT id FROM model_catalog WHERE kind='provider' AND coalesce(owner_id,'')='')"),report),
        "monthly":query(format!("{} UNION ALL {}",account("=:user_filter"),account("IS NULL")),include_str!("usage/monthly.sql")),
        "detach":query(format!("{source} WHERE kind='usage' AND parent_id IN @ids@ LIMIT ?"),include_str!("usage/detach.sql"))
            .replace("attributed AS (","attributed AS MATERIALIZED ("),
    })
}

const MILLION: f64 = 1_000_000.0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rates {
    input: f64,
    cached: f64,
    output: f64,
    known: bool,
    billed: bool,
}
impl Rates {
    fn valid(self) -> bool {
        self.known
            && [self.input, self.cached, self.output]
                .iter()
                .all(|n| n.is_finite() && *n >= 0.)
    }
}

fn writes(kind: &str) -> Option<(f64, f64)> {
    match kind {
        "openai" => Some((1.25, 2.5)),
        "anthropic" => Some((1.25, 2.)),
        _ => None,
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Meter {
    input: i64,
    output: i64,
    cached: i64,
    writes: i64,
    long: i64,
    cost: f64,
    actual: bool,
    known: bool,
}

fn settle(kind: &str, rates: Rates, mut meter: Meter) -> Meter {
    let m = &mut meter;
    m.input = m.input.max(0);
    m.output = m.output.max(0);
    m.cached = m.cached.clamp(0, m.input);
    m.writes = m.writes.clamp(0, m.input - m.cached);
    m.long = m.long.clamp(0, m.writes);
    if rates.billed && m.actual {
        // A non-finite value must fail persistence, never count as a free call.
        if m.cost < 0. {
            m.cost = f64::NAN
        }
        m.known = true;
    } else {
        m.actual = false;
        m.known = rates.valid() && (m.writes == 0 || writes(kind).is_some());
        let (short, long) = writes(kind).unwrap_or((1., 1.));
        let input = (m.input - m.cached - m.writes) as f64
            + (m.writes - m.long) as f64 * short
            + m.long as f64 * long;
        m.cost =
            (input * rates.input + m.cached as f64 * rates.cached + m.output as f64 * rates.output)
                / MILLION;
    }
    meter
}

#[repr(C)]
#[derive(Default, Debug)]
pub struct Amount {
    tokens: i64,
    cost: f64,
}
#[repr(C)]
#[derive(Default, Debug, PartialEq)]
enum Admission {
    #[default]
    Allowed,
    Tokens,
    Cost,
    Unknown,
}
use Admission::*;

#[repr(C)]
#[derive(Default, Debug)]
pub struct Reservation {
    amount: Amount,
    output: i64,
    error: Admission,
}

fn reserve(
    kind: &str,
    rates: Rates,
    limit: Amount,
    used: Amount,
    input: i64,
    output: i64,
) -> Result<Reservation, Admission> {
    let input = input.max(1);
    let mut output = if output <= 0 { 4096 } else { output };
    if used.tokens < 0 || !used.cost.is_finite() || used.cost < 0. {
        return Err(Unknown);
    }
    if limit.tokens > 0 {
        output = output.min(
            limit
                .tokens
                .saturating_sub(used.tokens)
                .saturating_sub(input),
        );
        if output < 1 {
            return Err(Tokens);
        }
    }
    let mut cost = 0.;
    if rates.billed && limit.cost > 0. && !rates.valid() {
        return Err(Unknown);
    }
    if rates.billed && rates.valid() {
        let highest = writes(kind).map_or(1., |(_, long)| long);
        let input_cost = input as f64 * (rates.input * highest).max(rates.cached) / MILLION;
        let rate = rates.output / MILLION;
        if limit.cost > 0. {
            let remaining = limit.cost - used.cost - input_cost;
            if !remaining.is_finite() || remaining < rate {
                return Err(Cost);
            }
            if rate > 0. && remaining < output as f64 * rate {
                output = (remaining / rate) as i64
            }
        }
        cost = input_cost + output as f64 * rate;
        if !cost.is_finite() {
            return Err(Unknown);
        }
    }
    Ok(Reservation {
        amount: Amount {
            tokens: input.checked_add(output).ok_or(Tokens)?,
            cost,
        },
        output,
        error: Allowed,
    })
}

#[no_mangle]
extern "C" fn zentrale_meter(kind: Text, rates: Rates, meter: Meter) -> Meter {
    settle(kind.read().unwrap_or_default(), rates, meter)
}
#[no_mangle]
extern "C" fn zentrale_reserve(
    kind: Text,
    rates: Rates,
    limit: Amount,
    used: Amount,
    input: i64,
    output: i64,
) -> Reservation {
    reserve(
        kind.read().unwrap_or_default(),
        rates,
        limit,
        used,
        input,
        output,
    )
    .unwrap_or_else(|error| Reservation {
        error,
        ..Reservation::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_bounds_and_explicit_costs() {
        let rates = Rates {
            input: 1.,
            cached: 0.1,
            output: 2.,
            known: true,
            billed: true,
        };
        let m = settle(
            "anthropic",
            rates,
            Meter {
                input: 10,
                writes: 30,
                long: 8,
                cached: 5,
                ..Meter::default()
            },
        );
        assert_eq!((m.writes, m.long, m.cost), (5, 5, 10.5 / MILLION));
        let reported = settle(
            "router",
            rates,
            Meter {
                cost: 0.3,
                actual: true,
                ..m
            },
        );
        assert!(reported.actual && reported.known && reported.cost == 0.3);
        let flat = settle(
            "router",
            Rates {
                billed: false,
                ..rates
            },
            reported,
        );
        assert!(!flat.known && !flat.actual && flat.cost == 5.5 / MILLION);
    }
    #[test]
    fn bound_output_by_both_budgets() {
        let r = Rates {
            input: MILLION,
            cached: 0.,
            output: MILLION,
            billed: true,
            known: true,
        };
        let used = || Amount {
            tokens: 40,
            cost: 10.,
        };
        let reserve_for = |cost| reserve("openai", r, Amount { tokens: 50, cost }, used(), 2, 50);
        assert_eq!(reserve_for(20.).unwrap().output, 5);
        assert_eq!(reserve_for(30.).unwrap().output, 8);
        assert_eq!(reserve_for(15.).unwrap_err(), Cost);
        assert!(reserve("x", r, Amount::default(), used(), i64::MAX, 1).is_err());
    }
}
