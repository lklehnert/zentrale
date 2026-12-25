//! Admin report. A change of time window or owner requests a new snapshot.
//! Metric, breakdown, keyboard navigation and paging operate on local data.
mod chart;
use super::*;
use crate::{
    browser::label as tr,
    forms::{append, rows, text},
};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use web_sys::{
    Element, HtmlButtonElement, HtmlInputElement, HtmlSelectElement,
    js_sys::{Array, Date, Function, Intl, JSON},
};

const QUERY: &str = "query($from:String,$to:String,$userId:ID,$projectId:ID){
  usageReport(from:$from,to:$to,userId:$userId,projectId:$projectId){
    day providerId modelId userId projectId purpose uncachedTokens cachedTokens outputTokens
    cacheWriteTokens realCost fictionalCost unknownPrices estimatedCosts unknownTokenCounts
    unknownCacheReads unknownCacheWrites requestCount
  }
  users{id name username} projects(limit:500){id name} modelProviders{id name}
}";
const DAY: f64 = 86_400_000.;
const KEYS: [&str; 5] = ["userId", "projectId", "modelId", "providerId", "purpose"];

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
fn format(f: &Function, v: f64) -> String {
    // Rust sums an empty sequence of floats to -0. Intl would print the sign.
    f.call1(&JsValue::NULL, &(v + 0.).into())
        .unwrap()
        .as_string()
        .unwrap()
}
fn locale() -> Array {
    Array::of1(&tr("de-DE", "en-US").into())
}
fn options(input: &str) -> web_sys::js_sys::Object {
    JSON::parse(input).unwrap().unchecked_into()
}
fn name<'a>(data: &'a Value, group: &str, id: &'a str) -> &'a str {
    let key = match group {
        "projectId" if id.is_empty() => return tr("Ohne Projekt", "No project"),
        "projectId" => "projects",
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

struct Report {
    from: HtmlInputElement,
    to: HtmlInputElement,
    user: HtmlSelectElement,
    project: HtmlSelectElement,
    content: Element,
    days: RefCell<Vec<String>>,
    data: RefCell<Value>,
    cost: Cell<bool>,
    group: Cell<usize>,
    number: Function,
    usd: Function,
    host: Option<Function>,
}

pub(super) fn open() {
    let root = Form::new(
        tr("Verbrauch", "Usage"),
        tr("Schließen", "Close"),
        "",
        json!({}),
    )
    .preview("div");
    Report::mount(&root, None);
}

#[wasm_bindgen]
pub struct UsageDashboard(Rc<Report>);
#[wasm_bindgen]
impl UsageDashboard {
    #[wasm_bindgen(constructor)]
    pub fn new(host: Element, send: Function) -> Self {
        Self(Report::mount(&host, Some(send)))
    }
    pub fn update(&self, data: &str, error: &str) {
        self.0
            .update(serde_json::from_str(data).unwrap_or_default(), error)
    }
}

impl Report {
    fn mount(host: &Element, send: Option<Function>) -> Rc<Self> {
        host.set_text_content(None);
        let root = append(host, "div", "");
        root.set_class_name("usage-report");
        if send.is_some() {
            append(&root, "h1", tr("Verbrauch", "Usage"));
        }
        append(
            &root,
            "p",
            tr(
                "Nutzung gemeinsamer Anbieter nach Konto, Modell und Zweck. Für ältere Arbeitsbereiche zählt das Konto des Besitzers.",
                "Shared provider usage by account, model and purpose. Older workspaces are attributed to their owners.",
            ),
        );
        let filters = append(&root, "div", "");
        filters.set_class_name("filters");
        let now = Date::now();
        let view = Rc::new(Self {
            from: date(
                &filters,
                tr("Von (UTC)", "From (UTC)"),
                &day(now - 29. * DAY),
            ),
            to: date(
                &filters,
                tr("Bis (exklusiv)", "To (exclusive)"),
                &day(now + DAY),
            ),
            user: field(&filters, tr("Benutzer", "User"), "select").unchecked_into(),
            project: field(&filters, tr("Projekt", "Project"), "select").unchecked_into(),
            content: append(&root, "div", ""),
            days: RefCell::default(),
            data: RefCell::default(),
            cost: Cell::new(false),
            group: Cell::new(0),
            number: Intl::NumberFormat::new(&locale(), &options("{}")).format(),
            usd: Intl::NumberFormat::new(
                &locale(),
                &options(r#"{"style":"currency","currency":"USD","maximumFractionDigits":6}"#),
            )
            .format(),
            host: send,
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
        self.content.set_text_content(None);
        self.data.replace(Value::Null);
        let start = self.from.value_as_number();
        let count = (self.to.value_as_number() - start) / DAY;
        if !(1.0..=366.0).contains(&count) || count.fract() != 0. {
            self.days.borrow_mut().clear();
            attr(
                &append(
                    &self.content,
                    "p",
                    tr(
                        "Wähle einen gültigen Zeitraum.",
                        "Choose a valid date range.",
                    ),
                ),
                "role",
                "alert",
            );
            return;
        }
        self.days.replace(
            (0..count as usize)
                .map(|i| day(start + i as f64 * DAY))
                .collect(),
        );
        let filter = |s: &HtmlSelectElement| Some(s.value()).filter(|v| !v.is_empty());
        append(&self.content, "p", tr("Wird geladen …", "Loading…"));
        let args = json!({"from":self.from.value(),"to":self.to.value(),"userId":filter(&self.user),"projectId":filter(&self.project)});
        if let Some(send) = &self.host {
            let _ = send.call2(&JsValue::NULL, &QUERY.into(), &args.to_string().into());
        } else {
            let view = self.clone();
            crate::watch::subscribe(
                QUERY,
                args,
                move |mut result| {
                    view.update(result["data"].take(), text(&result["errors"][0], "message"))
                },
                || {},
            );
        }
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
                        tr("Keine Daten verfügbar.", "No data available.")
                    } else {
                        error
                    },
                ),
                "role",
                "alert",
            );
            let weak = Rc::downgrade(self);
            let retry: HtmlButtonElement =
                append(&self.content, "button", tr("Erneut versuchen", "Retry")).unchecked_into();
            retry.set_type("button");
            let click = Closure::<dyn Fn()>::new(move || {
                if let Some(view) = weak.upgrade() {
                    view.refresh()
                }
            });
            retry.set_onclick(Some(click.into_js_value().unchecked_ref()));
            return;
        }
        for (select, key, field) in [
            (&self.user, "users", "userId"),
            (&self.project, "projects", "projectId"),
        ] {
            let current = select.value();
            select.set_text_content(None);
            option(select, "", tr("Alle", "All"));
            for r in rows(&data, key) {
                let id = text(r, "id");
                option(select, id, name(&data, field, id))
            }
            if !current.is_empty() && !rows(&data, key).iter().any(|r| r["id"] == current) {
                option(select, &current, &current)
            }
            select.set_value(&current)
        }
        self.data.replace(data);
        self.render();
    }

    fn measure(&self, v: &Value) -> f64 {
        if self.cost.get() {
            number(v, "realCost")
        } else {
            number(v, "uncachedTokens") + number(v, "cachedTokens") + number(v, "outputTokens")
        }
    }

    fn render(self: &Rc<Self>) {
        let data = self.data.borrow();
        let items: Vec<_> = rows(&data, "usageReport").iter().collect();
        let host = &self.content;
        host.set_text_content(None);
        if items.is_empty() {
            append(
                host,
                "p",
                tr(
                    "Für diesen Zeitraum gibt es keine Nutzung.",
                    "No usage in this period.",
                ),
            );
        }
        let totals = append(host, "dl", "");
        totals.set_class_name("totals");
        for (label, key, formatting) in [
            (tr("Anfragen", "Requests"), "requestCount", &self.number),
            (
                tr("Cache-Treffer (Tokens)", "Cache hits (tokens)"),
                "cachedTokens",
                &self.number,
            ),
            (tr("Bekannte Kosten", "Known costs"), "realCost", &self.usd),
        ] {
            let item = append(&totals, "div", "");
            append(&item, "dt", label);
            append(&item, "dd", &format(formatting, sum(&items, key)));
        }
        for (label, value, fmt) in [
            (
                tr(
                    "Vergleichswert für Flatrates (nicht berechnet)",
                    "Flat-rate equivalent (not billed)",
                ),
                sum(&items, "fictionalCost"),
                &self.usd,
            ),
            (
                tr("Nicht gemeldete Cache-Zähler", "Missing cache counters"),
                sum(&items, "unknownCacheReads") + sum(&items, "unknownCacheWrites"),
                &self.number,
            ),
            (
                tr("Unbekannte Preise", "Unknown prices"),
                sum(&items, "unknownPrices"),
                &self.number,
            ),
            (
                tr("Geschätzte Kosten", "Estimated costs"),
                sum(&items, "estimatedCosts"),
                &self.number,
            ),
            (
                tr("Unvollständige Tokenzählung", "Incomplete token counts"),
                sum(&items, "unknownTokenCounts"),
                &self.number,
            ),
        ] {
            if value > 0. {
                append(host, "p", &format!("{label} · {}", format(fmt, value)));
            }
        }
        self.chart(&data, &items);
        if items.is_empty() {
            return;
        }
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
            tr("Modell / Zweck", "Model / purpose"),
            tr("Benutzer / Projekt", "User / project"),
            "Input",
            tr("Cache gelesen", "Cache read"),
            tr("Cache geschrieben", "Cache written"),
            "Output",
            tr("Kosten", "Cost"),
        ] {
            attr(&append(&head, "th", column), "scope", "col")
        }
        let body = append(&table, "tbody", "");
        let details =
            groups
                .into_iter()
                .map(|([user, project, model, provider, purpose], entries, _)| {
                    let n = |key| format(&self.number, sum(&entries, key));
                    let amount = if sum(&entries, "unknownPrices") == sum(&entries, "requestCount")
                    {
                        "—".into()
                    } else {
                        format(&self.usd, sum(&entries, "realCost"))
                    };
                    [
                        model.into(),
                        format!("{provider} · {purpose}"),
                        name(&data, "userId", user).into(),
                        name(&data, "projectId", project).into(),
                        n("uncachedTokens"),
                        n("cachedTokens"),
                        n("cacheWriteTokens"),
                        n("outputTokens"),
                        amount,
                    ]
                });
        page(&body, details.collect::<Vec<_>>().into_iter());
    }
}

fn page(body: &Element, mut entries: std::vec::IntoIter<[String; 9]>) {
    for values in entries.by_ref().take(12) {
        let row = append(body, "tr", "");
        for i in [0, 2, 4, 5, 6, 7, 8] {
            let cell = append(&row, "td", &values[i]);
            if i < 4 {
                append(&cell, "small", &values[i + 1]);
            }
        }
    }
    if entries.len() == 0 {
        return;
    }
    forms::more_rows(body, move |table| page(table, entries))
}
