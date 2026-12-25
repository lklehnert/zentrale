//! Monthly limits are shared by all regular conversations and their model tools.
//! SQLite contains settled calls. In-flight holds belong to the request future.
use super::*;
use rusqlite::named_params;
use std::sync::Weak;
use zentrale_engine::usage::{self as meter, Admission, Amount, Meter, Rates};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tariff {
    input: f64,
    output: f64,
    cached: Option<f64>,
}

#[derive(Default)]
pub struct Budget {
    prices: HashMap<String, Rates>,
    holds: Mutex<Vec<(String, Weak<Amount>)>>,
}

impl Budget {
    pub fn configured() -> database::Result<Self> {
        let json = env::var("ZENTRALE_MODEL_RATES").unwrap_or_else(|_| "{}".into());
        let tariffs: HashMap<String, Tariff> = serde_json::from_str(&json)?;
        let mut budget = Self::default();
        for (model, t) in tariffs {
            let cached = t.cached.unwrap_or(t.input);
            if model.is_empty()
                || [t.input, t.output, cached]
                    .iter()
                    .any(|v| !v.is_finite() || *v < 0.)
            {
                return Err("invalid ZENTRALE_MODEL_RATES".into());
            }
            budget.prices.insert(
                model,
                Rates {
                    input: t.input,
                    output: t.output,
                    cached,
                    known: true,
                    billed: true,
                },
            );
        }
        Ok(budget)
    }

    pub fn price(&self, entry: &mut Value) {
        let Some(&rates) = self.prices.get(text(entry, "modelId")) else {
            return;
        };
        if entry["tokensKnown"] != true {
            return;
        }
        let tokens = |field: &str| entry[field].as_i64().unwrap_or_default();
        let bill = meter::settle(
            "openai",
            rates,
            Meter {
                input: tokens("inputTokens"),
                output: tokens("outputTokens"),
                cached: tokens("cachedTokens"),
                writes: tokens("cacheWriteTokens"),
                long: tokens("cacheWriteLongTokens"),
                ..Meter::default()
            },
        );
        if bill.known && bill.cost.is_finite() {
            entry["costKnown"] = true.into();
            entry["realCost"] = bill.cost.into();
            entry["estimated"] = true.into();
        }
    }

    pub fn hold(
        &self,
        db: &Connection,
        owner: &str,
        model: &str,
        bytes: i64,
    ) -> Result<Option<(Arc<Amount>, i64)>> {
        let limit=db.query_row("SELECT monthly_token_limit,monthly_cost_limit FROM users WHERE id=? AND NOT disabled",
            [owner], |r| Ok(Amount { tokens:r.get(0)?,cost:r.get(1)? })).optional()?.ok_or(Error::Session)?;
        if limit.tokens == 0 && limit.cost == 0. {
            return Ok(None);
        }
        let (mut used, missing_tokens, missing_cost) = db.query_row(
            meter::MONTH,
            named_params! {":initial_user":"initial-admin",":owner":owner},
            |r| {
                Ok((
                    Amount {
                        tokens: r.get(0)?,
                        cost: r.get(1)?,
                    },
                    r.get::<_, bool>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            },
        )?;
        if (limit.tokens > 0 && missing_tokens) || (limit.cost > 0. && missing_cost) {
            return Err("Für das Monatslimit fehlen Verbrauchsdaten.".into());
        }
        let mut holds = self.holds.lock().map_err(|_| Error::Internal)?;
        holds.retain(|(user, amount)| {
            let Some(amount) = amount.upgrade() else {
                return false;
            };
            if user == owner {
                used.tokens = used.tokens.saturating_add(amount.tokens);
                used.cost += amount.cost;
            }
            true
        });
        let rates = self.prices.get(model).copied().unwrap_or(Rates {
            billed: true,
            ..Rates::default()
        });
        let bound =
            meter::reserve("openai", rates, limit, used, bytes, 4096).map_err(
                |cause| match cause {
                    Admission::Tokens => {
                        "Das monatliche Tokenlimit reicht für diese Anfrage nicht aus."
                    }
                    Admission::Cost => {
                        "Das monatliche Kostenlimit reicht für diese Anfrage nicht aus."
                    }
                    _ => "Für dieses Modell ist kein Preis hinterlegt.",
                },
            )?;
        let amount = Arc::new(bound.amount);
        holds.push((owner.to_owned(), Arc::downgrade(&amount)));
        Ok(Some((amount, bound.output)))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE users(id,disabled,monthly_token_limit,monthly_cost_limit);
          INSERT INTO users VALUES('a',0,200,0),('b',0,0,1.0);
          CREATE TABLE usage_ledger(kind,id,parent_id,data,created_at);
          CREATE TABLE conversations(kind,id,data);
          CREATE TABLE shared_workspaces(kind,id,data);
          INSERT INTO usage_ledger VALUES('usage','old','','{}',date('now','start of month','-1 day'));").unwrap();
        c
    }
    #[test]
    fn simultaneous_calls_reserve_and_drop_releases_the_balance() {
        let c = db();
        let budget = Budget::default();
        let (hold, output) = budget.hold(&c, "a", "chat", 50).unwrap().unwrap();
        assert_eq!(output, 150);
        assert!(budget.hold(&c, "a", "other", 1).is_err());
        drop(hold);
        c.execute("INSERT INTO usage_ledger VALUES('usage','done','',?,datetime('now'))",
           [json!({"attribution":{"userId":"a"},"tokensKnown":true,"inputTokens":20,"outputTokens":30})]).unwrap();
        assert_eq!(budget.hold(&c, "a", "other", 50).unwrap().unwrap().1, 100);
        c.execute(
            "INSERT INTO usage_ledger VALUES('usage','unknown','',?,datetime('now'))",
            [json!({"attribution":{"userId":"a"}})],
        )
        .unwrap();
        assert!(budget.hold(&c, "a", "other", 1).is_err());
    }
    #[test]
    fn cost_limit_requires_prices_and_accounts_for_previous_monthly_spend() {
        let c = db();
        let mut budget = Budget::default();
        assert!(budget.hold(&c, "b", "chat", 10).is_err());
        budget.prices.insert(
            "chat".into(),
            Rates {
                input: 1000.,
                cached: 500.,
                output: 2000.,
                known: true,
                billed: true,
            },
        );
        let mut usage = json!({"attribution":{"userId":"b"},"modelId":"chat","tokensKnown":true,"inputTokens":200,"cachedTokens":100,"outputTokens":50});
        budget.price(&mut usage);
        assert_eq!(usage["realCost"], 0.25);
        assert_eq!(usage["estimated"], true);
        c.execute(
            "INSERT INTO usage_ledger VALUES('usage','bill','',?,datetime('now'))",
            [usage],
        )
        .unwrap();
        assert_eq!(budget.hold(&c, "b", "chat", 100).unwrap().unwrap().1, 250);
        assert!(budget.hold(&c, "b", "chat", 301).is_err());
        assert_eq!(budget.hold(&c, "a", "chat", 10).unwrap().unwrap().1, 190);
    }
}
