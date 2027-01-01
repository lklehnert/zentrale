//! The overview and detailed report count tokens and known costs identically.
use serde_json::Value;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Metric {
    #[default]
    Tokens,
    WithoutCache,
    Requests,
    Cost,
}

impl Metric {
    pub const ALL: [Self; 4] = [Self::Tokens, Self::WithoutCache, Self::Requests, Self::Cost];

    pub fn measure(self, row: &Value) -> f64 {
        let n = |k: &str| row[k].as_f64().unwrap_or_default();
        match self {
            // Input already includes cached context. Use the same counters as
            // the ledger and account limits, even if a cache count is inconsistent.
            Self::Tokens => n("inputTokens") + n("outputTokens"),
            Self::WithoutCache => n("uncachedTokens") + n("outputTokens"),
            Self::Requests => n("requestCount"),
            Self::Cost => n("realCost"),
        }
    }
}

/// A day with unpriced calls differs both from an empty day and a
/// day with an explicitly reported cost of zero.
#[derive(Clone, Copy, Default)]
pub(crate) struct PriceCoverage {
    calls: u64,
    unknown: u64,
}

impl PriceCoverage {
    pub fn include(&mut self, row: &Value) {
        self.calls += row["requestCount"].as_u64().unwrap_or_default();
        self.unknown += row["unknownPrices"].as_u64().unwrap_or_default();
    }

    pub fn unavailable(self) -> bool {
        self.calls > 0 && self.unknown == self.calls
    }
}

#[derive(Default)]
pub(crate) struct Series {
    pub bars: Vec<Bar>,
    pub totals: [f64; Metric::ALL.len()],
}

pub(crate) struct Bar {
    pub first: String,
    pub last: String,
    pub amounts: [f64; Metric::ALL.len()],
    pub prices: PriceCoverage,
}

impl Series {
    // ISO dates in ascending order, including days with no requests. Anchor
    // weeks at the end so the newest seven days are always a complete group.
    pub fn new(days: &[String], rows: &[Value]) -> Self {
        let step = if days.len() > 31 { 7 } else { 1 };
        let mut bars: Vec<_> = days
            .rchunks(step)
            .rev()
            .map(|chunk| Bar {
                first: chunk[0].clone(),
                last: chunk[chunk.len() - 1].clone(),
                amounts: [0.; Metric::ALL.len()],
                prices: PriceCoverage::default(),
            })
            .collect();
        let mut totals = [0.; Metric::ALL.len()];
        for row in rows {
            let Some(day) = row["day"].as_str() else {
                continue;
            };
            let Ok(i) = days.binary_search_by(|s| s.as_str().cmp(day)) else {
                continue;
            };
            let bucket = bars.len() - 1 - (days.len() - 1 - i) / step;
            bars[bucket].prices.include(row);
            for metric in Metric::ALL {
                let value = metric.measure(row);
                totals[metric as usize] += value;
                bars[bucket].amounts[metric as usize] += value;
            }
        }
        Self { bars, totals }
    }

    pub fn ceiling(&self, metric: Metric) -> f64 {
        let peak = self
            .bars
            .iter()
            .map(|bar| bar.amounts[metric as usize])
            .fold(0., f64::max);
        if peak == 0. {
            return 0.;
        }
        // Four grid intervals, with integral ticks for small request counts.
        let unit = 10_f64.powf((peak / 4.).log10().floor());
        let tick = [1., 1.25, 1.5, 2., 2.5, 3., 4., 5., 6., 8., 10.]
            .into_iter()
            .map(|m| m * unit)
            .find(|&v| 4. * v >= peak)
            .unwrap_or(peak / 4.);
        4. * if metric == Metric::Cost {
            tick
        } else {
            tick.ceil()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sums_models_and_users_without_double_counting_cache_or_inventing_costs() {
        let days = ["2026-12-30", "2026-12-31", "2027-01-01"].map(str::to_owned);
        let rows = [
            json!({"day":days[2],"requestCount":1,"inputTokens":41,"uncachedTokens":31,"cachedTokens":10,"outputTokens":5,"unknownPrices":1}),
            json!({"day":days[0],"requestCount":2,"inputTokens":23,"uncachedTokens":20,"cachedTokens":3,"outputTokens":1,"realCost":0.001}),
            json!({"day":days[0],"requestCount":3,"inputTokens":5,"uncachedTokens":5,"realCost":0.004}),
            json!({"day":"2027-01-02","requestCount":7}),
        ];
        let s = Series::new(&days, &rows);
        assert_eq!(s.bars[0].amounts, [29., 26., 5., 0.005]);
        assert_eq!(s.bars[1].amounts, [0.; Metric::ALL.len()]);
        assert_eq!(s.totals, [75., 62., 6., 0.005]);
        assert!(s.ceiling(Metric::Cost) >= 0.005);
        assert!(s.ceiling(Metric::Tokens) >= 46.);
    }

    #[test]
    fn distinguishes_unknown_prices_from_free_calls_and_empty_days() {
        let days = ["01", "02", "03", "04"].map(str::to_owned);
        let rows = [
            json!({"day":"01","requestCount":2,"unknownPrices":2}),
            json!({"day":"02","requestCount":1,"realCost":0.0}),
            json!({"day":"03","requestCount":2,"unknownPrices":2}),
            json!({"day":"03","requestCount":1,"realCost":0.25}),
        ];
        let s = Series::new(&days, &rows);
        assert!(s.bars[0].prices.unavailable());
        assert!(s.bars[1..].iter().all(|bar| !bar.prices.unavailable()));
        assert_eq!(s.totals[Metric::Cost as usize], 0.25);
    }

    #[test]
    fn context_is_a_subset_of_input_even_for_large_totals_and_inconsistent_cache_counts() {
        let row = json!({"inputTokens": 12_500_000_000_u64, "cachedTokens": 11_000_000_000_u64,
            "uncachedTokens":1_500_000_000, "cacheWriteTokens":330, "outputTokens":25_000_000});
        assert_eq!(Metric::Tokens.measure(&row), 12_525_000_000.);
        assert_eq!(Metric::WithoutCache.measure(&row), 1_525_000_000.);
        let invalid =
            json!({"inputTokens":9, "cachedTokens":10, "uncachedTokens":0, "outputTokens":2});
        assert_eq!(Metric::Tokens.measure(&invalid), 11.);
        assert_eq!(Metric::WithoutCache.measure(&invalid), 2.);
    }

    #[test]
    fn ninety_days_include_the_partial_first_week_and_every_day_exactly_once() {
        let days: Vec<_> = (0..90).map(|d| format!("{d:02}")).collect();
        let rows: Vec<_> = days
            .iter()
            .map(|day| json!({"day":day,"requestCount":1}))
            .collect();
        let s = Series::new(&days, &rows);
        assert_eq!(s.bars.len(), 13);
        assert_eq!(s.bars[0].first, "00");
        assert_eq!(s.bars[0].last, "05");
        assert_eq!(s.bars[0].amounts[Metric::Requests as usize], 6.);
        assert_eq!(s.bars[12].first, "83");
        assert_eq!(s.bars[12].last, "89");
        assert_eq!(
            s.bars
                .iter()
                .map(|b| b.amounts[Metric::Requests as usize])
                .sum::<f64>(),
            90.
        );
        assert_eq!(s.ceiling(Metric::Cost), 0.);
    }

    #[test]
    fn one_day_and_empty_data_have_stable_scales() {
        let days = ["2027-01-01".to_string()];
        let s = Series::new(&days, &[json!({"day":days[0],"requestCount":1})]);
        assert_eq!(s.bars.len(), 1);
        assert_eq!(s.ceiling(Metric::Requests), 4.);
        assert_eq!(Series::new(&days, &[]).ceiling(Metric::Tokens), 0.);
    }
}
