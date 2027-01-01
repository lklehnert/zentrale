use super::*;
use web_sys::{Event, KeyboardEvent};

const COLORS: [&str; 8] = [
    "#2676db", "#10a37f", "#d5831a", "#986be7", "#d44e79", "#648239", "#678097", "#b75a39",
];
fn style(el: &Element, v: &str) {
    attr(el, "style", v)
}
fn button(root: &Element, label: &str) -> HtmlButtonElement {
    let b: HtmlButtonElement = append(root, "button", label).unchecked_into();
    b.set_type("button");
    b
}
impl Report {
    fn controls(self: &Rc<Self>, root: &Element) {
        let controls = append(root, "div", "");
        controls.set_class_name("filters");
        for (metric, caption) in [
            (Metric::Tokens, tr("Tokens gesamt")),
            (Metric::WithoutCache, tr("Ohne Cache")),
            (Metric::Requests, tr("Aufrufe")),
            (Metric::Cost, tr("Kosten")),
        ] {
            let b = button(&controls, caption);
            attr(
                &b,
                "aria-pressed",
                if self.metric.get() == metric {
                    "true"
                } else {
                    "false"
                },
            );
            let weak = Rc::downgrade(self);
            let click = Closure::<dyn Fn()>::new(move || {
                if let Some(view) = weak.upgrade()
                    && view.metric.replace(metric) != metric
                {
                    view.render();
                    view.focus("[aria-pressed=true]")
                }
            });
            b.set_onclick(Some(click.into_js_value().unchecked_ref()));
        }
        let group: HtmlSelectElement =
            field(&controls, tr("Aufschlüsselung"), "select").unchecked_into();
        for (key, label) in KEYS
            .iter()
            .zip([tr("Benutzer"), tr("Modell"), tr("Anbieter"), tr("Zweck")])
            .skip(usize::from(self.personal))
        {
            option(&group, key, label)
        }
        group.set_selected_index((self.group.get() - usize::from(self.personal)) as i32);
        let weak = Rc::downgrade(self);
        let change = Closure::<dyn Fn(Event)>::new(move |e: Event| {
            if let Some(view) = weak.upgrade() {
                let select = e
                    .current_target()
                    .unwrap()
                    .unchecked_into::<HtmlSelectElement>();
                if let Some(index) = KEYS.iter().position(|k| *k == select.value()) {
                    view.group.set(index);
                    view.render();
                    view.focus("select")
                }
            }
        });
        group.set_onchange(Some(change.into_js_value().unchecked_ref()));
    }
    fn focus(&self, key: &str) {
        if let Ok(Some(el)) = self.content.query_selector(key) {
            let _ = el.unchecked_into::<web_sys::HtmlElement>().focus();
        }
    }

    pub(super) fn chart(self: &Rc<Self>, data: &Value, items: &[&Value]) {
        let root = append(&self.content, "section", "");
        attr(&root, "aria-label", tr("Verbrauch pro Tag"));
        self.controls(&root);
        let key = KEYS[self.group.get()];
        let days = self.days.borrow();
        let mut prices = vec![PriceCoverage::default(); days.len()];
        let mut stacks = vec![HashMap::new(); days.len()];
        let mut names = HashMap::new();
        for row in items {
            let Ok(i) = days.binary_search_by(|s| s.as_str().cmp(text(row, "day"))) else {
                continue;
            };
            prices[i].include(row);
            let amount = self.measure(row);
            if amount <= 0. {
                continue;
            }
            let id = text(row, key);
            *stacks[i].entry(id).or_insert(0.) += amount;
            names.entry(id).or_insert_with(|| name(data, key, id));
        }
        let mut series: Vec<_> = names.into_iter().collect();
        let order = Intl::Collator::new(&locale(), &options("{}")).compare();
        series.sort_by(|a, b| {
            let cmp = order
                .call2(&JsValue::NULL, &a.1.into(), &b.1.into())
                .unwrap()
                .as_f64()
                .unwrap() as i32;
            cmp.cmp(&0).then_with(|| a.0.cmp(b.0))
        });
        let scroll = append(&root, "div", "");
        scroll.set_class_name("scroll");
        let chart = append(&scroll, "div", "");
        style(
            &chart,
            &format!("min-width:{}px", (days.len() * 8).max(240)),
        );
        let bars = append(&chart, "div", "");
        bars.set_class_name("bars");
        let ticks = append(&chart, "div", "");
        ticks.set_class_name("ticks");
        let highest = stacks
            .iter()
            .map(|s| s.values().sum::<f64>())
            .fold(0., f64::max);
        let fmt = if self.metric.get() == Metric::Cost {
            &self.usd
        } else {
            &self.number
        };
        let long = Intl::DateTimeFormat::new(
            &locale(),
            &options(r#"{"dateStyle":"long","timeZone":"UTC"}"#),
        )
        .format();
        let short = short_dates();
        for (i, (day, values)) in days.iter().zip(stacks).enumerate() {
            let stamp = Date::parse(day);
            if i % days.len().div_ceil(6) == 0 || i == days.len() - 1 {
                append(&ticks, "span", &format(&short, stamp));
            }
            let b = button(&bars, "");
            attr(&b, "data-usage-day", day);
            let total = if self.metric.get() == Metric::Cost && prices[i].unavailable() {
                tr("Preis unbekannt").to_owned()
            } else {
                format(fmt, values.values().sum())
            };
            let mut label = format!("{day}: {total}");
            let mut segments = Vec::new();
            for (j, (id, caption)) in series.iter().enumerate() {
                if let Some(value) = values.get(id) {
                    let part = append(&b, "span", "");
                    attr(&part, "data-usage-segment", id);
                    let color = COLORS[j % COLORS.len()];
                    style(
                        &part,
                        &format!("height:{}%;background:{color}", value / highest * 100.),
                    );
                    let amount = format(fmt, *value);
                    label.push_str(&format!(", {caption}: {amount}"));
                    segments.push((caption.to_string(), amount, color));
                }
            }
            attr(&b, "aria-label", &label);
            tooltip(&b, format(&long, stamp), segments, total);
        }
        if !series.is_empty() {
            let legend = append(&root, "ul", "");
            attr(&legend, "aria-label", tr("Legende"));
            for (j, (_, caption)) in series.iter().enumerate() {
                style(
                    &append(&legend, "li", caption),
                    &format!("--series:{}", COLORS[j % COLORS.len()]),
                );
            }
        }
    }
}

fn tooltip(
    b: &HtmlButtonElement,
    day: String,
    segments: Vec<(String, String, &'static str)>,
    total: String,
) {
    let event = Closure::<dyn Fn(Event)>::new(move |e: Event| {
        let target = e.current_target().unwrap().unchecked_into::<Element>();
        let Some(root) = target.closest("section").unwrap() else {
            return;
        };
        if let Some(key) = e.dyn_ref::<KeyboardEvent>() {
            if key.key() != "Escape" || root.query_selector("[role=tooltip]").unwrap().is_none() {
                return;
            }
            e.prevent_default();
        }
        if let Some(tip) = root.query_selector("[role=tooltip]").unwrap() {
            tip.remove()
        }
        if !matches!(e.type_().as_str(), "mouseenter" | "focus") {
            return;
        }
        let tip = append(&root, "div", &day);
        attr(&tip, "role", "tooltip");
        let groups = append(&tip, "dl", "");
        for (label, amount, color) in &segments {
            style(&append(&groups, "dt", label), &format!("--series:{color}"));
            append(&groups, "dd", amount);
        }
        append(&tip, "strong", &format!("{} {total}", tr("Summe")));
        let bar = target.get_bounding_client_rect();
        let container = root.get_bounding_client_rect();
        let left = (bar.x() - container.x() + bar.width() / 2. - tip.client_width() as f64 / 2.)
            .clamp(0., (container.width() - tip.client_width() as f64).max(0.));
        style(
            &tip,
            &format!(
                "left:{left}px;bottom:{}px",
                container.bottom() - bar.top() + 4.
            ),
        );
    });
    let event = event.into_js_value();
    for kind in ["mouseenter", "mouseleave", "focus", "blur", "keydown"] {
        b.add_event_listener_with_callback(kind, event.unchecked_ref())
            .unwrap()
    }
}
