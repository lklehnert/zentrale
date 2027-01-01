//! Usage report. A change of time window or owner requests a new snapshot.
//! Metric, breakdown, keyboard navigation and paging operate on local data.
mod chart;
use super::*;
use crate::forms::{append, rows, text};
use crate::usage::{Metric, PriceCoverage};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use web_sys::{
    Element, HtmlButtonElement, HtmlInputElement, HtmlSelectElement,
    js_sys::{Array, Date, Function, Intl, JSON},
};

const DAY: f64 = 86_400_000.;
const KEYS: [&str; 4] = ["userId", "modelId", "providerId", "purpose"];

fn attr(e: &Element, k: &str, v: &str) {
    e.set_attribute(k, v).unwrap()
}
fn day(t: f64) -> String {
    String::from(Date::new(&t.into()).to_iso_string())[..10].to_string()
}
fn field(root: &Element, caption: &str, tag: &str) -> Element {
    append(&append(root, "label", caption), tag, "")
}
fn option(select: &Element, id: &str, name: &str) {
    attr(&append(select, "option", name), "value", id);
}
fn date(root: &Element, caption: &str, value: &str) -> HtmlInputElement {
    let date: HtmlInputElement = field(root, caption, "input").unchecked_into();
    date.set_type("date");
    date.set_value(value);
    date
}
fn number(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap_or_default()
}
fn sum(items: &[&Value], key: &str) -> f64 {
    items.iter().map(|v| number(v, key)).sum()
}
pub(super) fn format(f: &Function, v: f64) -> String {
    // Rust sums an empty sequence of floats to -0. Intl would print the sign.
    f.call1(&JsValue::NULL, &(v + 0.).into())
        .unwrap()
        .as_string()
        .unwrap()
}
pub(super) fn formatter(options_json: &str) -> Function {
    Intl::NumberFormat::new(&locale(), &options(options_json)).format()
}
fn locale() -> Array {
    Array::of1(&tr("de-DE").into())
}
fn options(input: &str) -> web_sys::js_sys::Object {
    JSON::parse(input).unwrap().unchecked_into()
}
fn name<'a>(data: &'a Value, group: &str, id: &'a str) -> &'a str {
    if id.is_empty() {
        return tr("Nicht gemeldet");
    }
    let key = match group {
        "purpose" => {
            return match id {
                "chat" => "Chat",
                "main" => tr("Hauptagent"),
                "approval" => tr("Freigabeprüfungen"),
                "goal_review" => tr("Zielprüfung"),
                "side" => tr("Nebenfrage"),
                "humanizer" => "Humanizer",
                _ => id,
            };
        }
        "userId" => "users",
        "providerId" => "modelProviders",
        _ => return id,
    };
    rows(data, key)
        .iter()
        .find(|r| r["id"] == id)
        .and_then(|r| {
            [text(r, "name"), text(r, "username")]
                .into_iter()
                .find(|n| !n.is_empty())
        })
        .unwrap_or(id)
}

pub(super) fn no_prices<'a>(items: impl IntoIterator<Item = &'a Value>) -> bool {
    let mut prices = PriceCoverage::default();
    for row in items {
        prices.include(row);
    }
    prices.unavailable()
}

/// Explain the same counters on both pages. Prices only cover calls
/// for which the provider or the configured tariff supplied a cost.
pub(super) fn explain(items: &[Value]) -> Vec<String> {
    use crate::translation::fill;
    let numbers = formatter("{}");
    let sum = |key| items.iter().map(|item| number(item, key)).sum::<f64>();
    let fmt = |v| format(&numbers, v);
    let input = sum("inputTokens");
    let cached = input - sum("uncachedTokens");
    let output = sum("outputTokens");
    let mut breakdown = fill(tr("{} Eingabe + {} Ausgabe"), &[&fmt(input), &fmt(output)]);
    if cached > 0. {
        let percent = formatter(r#"{"style":"percent","maximumFractionDigits":1}"#);
        let share = format(&percent, cached / (input + output));
        breakdown.push_str(&fill(
            tr(" · {} aus dem Cache ({} aller Tokens)"),
            &[&fmt(cached), &share],
        ));
    }
    let mut notes = vec![breakdown];
    let requests = sum("requestCount");
    let unknown = sum("unknownPrices");
    let estimated = sum("estimatedCosts");
    if unknown > 0. || estimated > 0. {
        let mut prices = fill(
            tr("Kosten für {} von {} Aufrufen bekannt"),
            &[&fmt(requests - unknown), &fmt(requests)],
        );
        if estimated > 0. {
            prices.push_str(&fill(tr(", davon {} geschätzt"), &[&fmt(estimated)]));
        }
        notes.push(prices);
    }
    let incomplete = sum("unknownTokenCounts");
    if incomplete > 0. {
        notes.push(fill(
            tr("Unvollständige Tokenzählung bei {} Aufrufen"),
            &[&fmt(incomplete)],
        ));
    }
    if sum("cachedTokens") > cached {
        notes.push(tr("Einzelne Cache-Zähler übersteigen die Eingabe. Maßgeblich ist die gemeldete Eingabe.").to_owned());
    }
    notes
}

struct Report {
    personal: bool,
    request: Cell<u64>,
    from: HtmlInputElement,
    to: HtmlInputElement,
    user: Option<HtmlSelectElement>,
    content: Element,
    days: RefCell<Vec<String>>,
    data: RefCell<Value>,
    metric: Cell<Metric>,
    group: Cell<usize>,
    number: Function,
    usd: Function,
}

#[derive(Default, Clone, Copy)]
pub(super) enum Period {
    Month,
    #[default]
    ThirtyDays,
    NinetyDays,
}

impl Period {
    pub(super) const ALL: [Self; 3] = [Self::Month, Self::ThirtyDays, Self::NinetyDays];

    // Reports take UTC dates and an exclusive upper bound.
    pub(super) fn range(self) -> (String, String) {
        let now = Date::now();
        let start = match self {
            Self::Month => format!("{}01", &day(now)[..8]),
            Self::ThirtyDays => day(now - 29. * DAY),
            Self::NinetyDays => day(now - 89. * DAY),
        };
        (start, day(now + DAY))
    }
}

fn days(start: f64, count: usize) -> Vec<String> {
    (0..count).map(|i| day(start + i as f64 * DAY)).collect()
}

pub(super) fn range_days(from: &str, to: &str) -> Vec<String> {
    let start = Date::parse(from);
    days(start, ((Date::parse(to) - start) / DAY) as usize)
}

pub(super) fn short_dates() -> Function {
    Intl::DateTimeFormat::new(
        &locale(),
        &options(r#"{"month":"short","day":"numeric","timeZone":"UTC"}"#),
    )
    .format()
}

pub(super) fn open(personal: bool) {
    open_range(personal, Period::ThirtyDays)
}

pub(super) fn open_range(personal: bool, period: Period) {
    let title = if personal {
        tr("Mein Verbrauch")
    } else {
        tr("Verbrauch aller Konten")
    };
    let form = Form::new(title, tr("Aktualisieren"), "", json!({})).settings_page();
    let root = append(&form.controls, "div", "");
    root.set_class_name("preview");
    let view = Report::mount(&root, personal, period);
    form.execute(
        move |_, _| {
            let view = view.clone();
            async move { Ok(forms::Submitted::Update(Box::new(move || view.refresh()))) }
        },
        |_| {},
    );
}

impl Report {
    fn mount(host: &Element, personal: bool, period: Period) -> Rc<Self> {
        host.set_text_content(None);
        let root = append(host, "div", "");
        root.set_class_name("usage-report");
        let filters = append(&root, "div", "");
        filters.set_class_name("filters");
        let (from, to) = period.range();
        let view = Rc::new(Self {
            personal,
            request: Cell::new(0),
            from: date(&filters, tr("Von (UTC)"), &from),
            to: date(&filters, tr("Bis (exklusiv)"), &to),
            user: (!personal).then(|| field(&filters, tr("Benutzer"), "select").unchecked_into()),
            content: append(&root, "div", ""),
            days: RefCell::default(),
            data: RefCell::default(),
            metric: Cell::new(Metric::Tokens),
            group: Cell::new(usize::from(personal)),
            number: formatter("{}"),
            usd: formatter(r#"{"style":"currency","currency":"USD","maximumFractionDigits":6}"#),
        });
        let weak = Rc::downgrade(&view);
        let change = Closure::<dyn Fn()>::new(move || {
            if let Some(view) = weak.upgrade() {
                view.refresh()
            }
        });
        filters
            .unchecked_ref::<web_sys::HtmlElement>()
            .set_onchange(Some(change.into_js_value().unchecked_ref()));
        view.refresh();
        view
    }

    fn refresh(self: &Rc<Self>) {
        let request = self.request.get().wrapping_add(1);
        self.request.set(request);
        self.content.set_text_content(None);
        self.data.replace(Value::Null);
        let start = self.from.value_as_number();
        let count = (self.to.value_as_number() - start) / DAY;
        if !(1.0..=366.0).contains(&count) || count.fract() != 0. {
            self.days.borrow_mut().clear();
            attr(
                &append(&self.content, "p", tr("Wähle einen gültigen Zeitraum.")),
                "role",
                "alert",
            );
            return;
        }
        self.days.replace(days(start, count as usize));
        append(&self.content, "p", tr("Wird geladen …"));
        let args = json!({"from":self.from.value(),"to":self.to.value(),
            "userId":self.user.as_ref().map(HtmlSelectElement::value)});
        let view = Rc::downgrade(self);
        let query = if self.personal {
            "myUsageReport"
        } else {
            "usageReport"
        };
        // A report is a snapshot. Recomputing it on every chat update also
        // stalls delivery of messages on the shared events socket.
        wasm_bindgen_futures::spawn_local(async move {
            let result = crate::browser::post(query, args).await;
            if let Some(view) = view.upgrade()
                && view.request.get() == request
                && view.content.is_connected()
            {
                match result {
                    Ok(data) => view.update(data, ""),
                    Err(error) => view.update(Value::Null, &error),
                }
            }
        });
    }

    fn update(self: &Rc<Self>, data: Value, error: &str) {
        if self.days.borrow().is_empty() {
            return;
        }
        self.content.set_text_content(None);
        if !error.is_empty() || !data["usageReport"].is_array() {
            attr(
                &append(
                    &self.content,
                    "p",
                    if error.is_empty() {
                        tr("Keine Daten verfügbar.")
                    } else {
                        error
                    },
                ),
                "role",
                "alert",
            );
            let weak = Rc::downgrade(self);
            let retry: HtmlButtonElement = append(
                &self.content,
                "button",
                crate::appearance::variant("Erneut versuchen", "Retry"),
            )
            .unchecked_into();
            retry.set_type("button");
            let click = Closure::<dyn Fn()>::new(move || {
                if let Some(view) = weak.upgrade() {
                    view.refresh()
                }
            });
            retry.set_onclick(Some(click.into_js_value().unchecked_ref()));
            return;
        }
        if let Some(select) = &self.user {
            let current = select.value();
            select.set_text_content(None);
            option(select, "", tr("Alle"));
            for r in rows(&data, "users") {
                let id = text(r, "id");
                option(select, id, name(&data, "userId", id))
            }
            if !current.is_empty() && !rows(&data, "users").iter().any(|r| r["id"] == current) {
                option(select, &current, &current)
            }
            select.set_value(&current)
        }
        self.data.replace(data);
        self.render();
    }

    fn measure(&self, v: &Value) -> f64 {
        self.metric.get().measure(v)
    }

    fn render(self: &Rc<Self>) {
        let data = self.data.borrow();
        let entries = rows(&data, "usageReport");
        let items: Vec<_> = entries.iter().collect();
        let host = &self.content;
        host.set_text_content(None);
        if items.is_empty() {
            append(host, "p", tr("Für diesen Zeitraum gibt es keine Nutzung."));
            return;
        }
        let totals = append(host, "dl", "");
        totals.set_class_name("totals");
        for (label, metric) in [
            (tr("Tokens gesamt"), Metric::Tokens),
            (tr("Ohne Cache"), Metric::WithoutCache),
            (tr("Modellaufrufe"), Metric::Requests),
            (tr("Bekannte Kosten"), Metric::Cost),
        ] {
            let formatting = if metric == Metric::Cost {
                &self.usd
            } else {
                &self.number
            };
            let value = items.iter().map(|row| metric.measure(row)).sum();
            let item = append(&totals, "div", "");
            append(&item, "dt", label);
            let amount = if metric == Metric::Cost && no_prices(entries) {
                "–".to_owned()
            } else {
                format(formatting, value)
            };
            append(&item, "dd", &amount);
        }
        for line in explain(entries) {
            append(host, "p", &line);
        }
        for (label, value, fmt) in [
            (
                tr("Vergleichswert für Flatrates (nicht berechnet)"),
                sum(&items, "fictionalCost"),
                &self.usd,
            ),
            (
                tr("Nicht gemeldete Cache-Zähler"),
                sum(&items, "unknownCacheReads") + sum(&items, "unknownCacheWrites"),
                &self.number,
            ),
        ] {
            if value > 0. {
                append(host, "p", &format!("{label}, {}", format(fmt, value)));
            }
        }
        self.chart(&data, &items);
        let mut groups = BTreeMap::new();
        for row in items {
            groups
                .entry(KEYS.map(|k| text(row, k)))
                .or_insert_with(Vec::new)
                .push(row);
        }
        let mut groups: Vec<_> = groups
            .into_iter()
            .map(|(key, entries)| {
                let total: f64 = entries.iter().map(|entry| self.measure(entry)).sum();
                (key, entries, total)
            })
            .collect();
        groups.sort_by(|a, b| b.2.total_cmp(&a.2));
        let scroll = append(host, "div", "");
        scroll.set_class_name("scroll");
        let table = append(&scroll, "table", "");
        let head = append(&append(&table, "thead", ""), "tr", "");
        for column in [
            tr("Modell / Zweck"),
            tr("Benutzer"),
            tr("Aufrufe"),
            tr("Tokens gesamt"),
            tr("Eingabe ohne Cache"),
            tr("Cache gelesen"),
            tr("Ausgabe"),
            tr("Cache geschrieben"),
            tr("Kosten"),
        ] {
            attr(&append(&head, "th", column), "scope", "col")
        }
        let body = append(&table, "tbody", "");
        let details = groups
            .into_iter()
            .map(|([user, model, provider, purpose], entries, _)| {
                let n = |key| format(&self.number, sum(&entries, key));
                let amount = if no_prices(entries.iter().copied()) {
                    tr("Nicht gemeldet").to_owned()
                } else {
                    format(&self.usd, sum(&entries, "realCost"))
                };
                [
                    model.into(),
                    [provider, name(&data, "purpose", purpose)]
                        .into_iter()
                        .filter(|v| !v.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · "),
                    name(&data, "userId", user).into(),
                    n("requestCount"),
                    format(
                        &self.number,
                        entries.iter().map(|row| Metric::Tokens.measure(row)).sum(),
                    ),
                    n("uncachedTokens"),
                    format(
                        &self.number,
                        sum(&entries, "inputTokens") - sum(&entries, "uncachedTokens"),
                    ),
                    n("outputTokens"),
                    n("cacheWriteTokens"),
                    amount,
                ]
            });
        page(&body, details.collect::<Vec<_>>().into_iter());
    }
}

fn page(body: &Element, mut entries: std::vec::IntoIter<[String; 10]>) {
    for values in entries.by_ref().take(12) {
        let row = append(body, "tr", "");
        for i in [0, 2, 3, 4, 5, 6, 7, 8, 9] {
            let cell = append(&row, "td", &values[i]);
            if i == 0 {
                append(&cell, "small", &values[i + 1]);
            }
        }
    }
    if entries.len() == 0 {
        return;
    }
    forms::more_rows(body, move |table| page(table, entries))
}
