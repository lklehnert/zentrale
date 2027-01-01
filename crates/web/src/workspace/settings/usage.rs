use super::*;
use crate::usage::{Metric, Series};
use gpui_kit::Div;
use web_sys::js_sys::Date;

#[derive(Default)]
pub(super) struct Chart {
    pub days: Vec<String>,
    series: Series,
    labels: Vec<String>,
    metric: Metric,
    no_prices: bool,
    selected: usize,
    preview: Option<usize>,
}

impl Chart {
    pub fn clear(&mut self) {
        *self = Self {
            metric: self.metric,
            ..Self::default()
        };
    }

    pub fn update(&mut self, items: &[Value]) {
        self.series = Series::new(&self.days, items);
        self.no_prices = report::no_prices(items);
        let short = report::short_dates();
        let date = |day: &str| report::format(&short, Date::parse(day));
        self.labels = self
            .series
            .bars
            .iter()
            .map(|b| {
                if b.first == b.last {
                    date(&b.first)
                } else {
                    format!("{} – {}", date(&b.first), date(&b.last))
                }
            })
            .collect();
        self.selected = self
            .series
            .bars
            .iter()
            .rposition(|b| b.amounts.iter().any(|&v| v > 0.))
            .unwrap_or_default();
    }

    fn metrics(&self, narrow: bool, cx: &mut Context<Workspace>) -> Div {
        let compact = report::formatter(r#"{"notation":"compact","maximumSignificantDigits":3}"#);
        let currency = report::formatter(
            r#"{"style":"currency","currency":"USD","maximumSignificantDigits":5}"#,
        );
        let value_size = if narrow {
            16.
        } else if self.series.totals[Metric::Tokens as usize] >= 1_000_000_000. {
            17.
        } else {
            20.
        };
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .py_3()
            .children(Metric::ALL.map(|metric| {
                let active = metric == self.metric;
                let number = formatter(metric);
                let name = label(metric);
                let total = self.series.totals[metric as usize];
                let exact = report::format(&number, total);
                let description = if metric == Metric::Cost && self.no_prices {
                    tr("Keine Preisangaben für diesen Zeitraum.").to_owned()
                } else {
                    format!("{name} · {exact}")
                };
                let value = if metric == Metric::Cost && self.no_prices {
                    "–".to_owned()
                } else if exact.chars().count() > if narrow { 11 } else { 14 } {
                    if metric == Metric::Cost {
                        report::format(&currency, total)
                    } else {
                        report::format(&compact, total)
                    }
                } else {
                    exact
                };
                control(("usage-metric", metric as usize), cx, move |w| {
                    w.preferences.chart.metric = metric
                })
                .ghost()
                .flex_1()
                .min_w(gpui_kit::relative(if narrow { 0.45 } else { 0.2 }))
                .h(px(if narrow { 62. } else { 76. }))
                .px(px(if narrow { 6. } else { 9. }))
                .rounded_lg()
                .justify_start()
                .selected(active)
                .when(active, |b| b.bg(color(TINT)))
                .tooltip(description.clone())
                .accessibility_label(description)
                .child(
                    stack()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(if narrow { 12. } else { 14. }))
                                .text_color(color(if active { ACCENT } else { MUTED }))
                                .child(if narrow && metric == Metric::Cost {
                                    tr("Kosten")
                                } else {
                                    name
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(value_size))
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(color(if active { ACCENT } else { INK }))
                                .child(value),
                        ),
                )
            }))
    }

    fn plot(&self, narrow: bool, cx: &mut Context<Workspace>) -> Div {
        let metric = self.metric;
        let ceiling = self.series.ceiling(metric);
        if ceiling == 0. {
            return note(match metric {
                Metric::Tokens => tr("Keine Tokens gemeldet."),
                Metric::WithoutCache => tr("Keine Tokens außerhalb des Caches."),
                Metric::Requests => tr("Keine Anfragen gemeldet."),
                Metric::Cost if self.no_prices => tr("Keine Preisangaben für diesen Zeitraum."),
                Metric::Cost => tr("Keine berechenbaren Kosten in diesem Zeitraum."),
            });
        }
        let bars = &self.series.bars;
        let height = if narrow { 132. } else { 160. };
        let gutter = if narrow { 70. } else { 78. };
        let current = self
            .preview
            .filter(|&i| i < bars.len())
            .unwrap_or(self.selected);
        let axis = report::formatter(r#"{"notation":"compact","maximumSignificantDigits":4}"#);
        let ticks = stack()
            .h(px(height + 16.))
            .justify_between()
            .children((0..=4).rev().map(|i| {
                let value = report::format(&axis, ceiling * i as f64 / 4.);
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(gutter - 8.))
                            .whitespace_nowrap()
                            .text_right()
                            .line_height(px(16.))
                            .text_xs()
                            .text_color(color(MUTED))
                            .child(value),
                    )
                    .child(div().flex_1().h(px(1.)).bg(color(LINE)))
            }));
        let number = formatter(metric);
        let last = bars.len() - 1;
        let amount = |i: usize| {
            let bar = &bars[i];
            if metric == Metric::Cost && bar.prices.unavailable() {
                tr("Preis unbekannt").to_owned()
            } else {
                report::format(&number, bar.amounts[metric as usize])
            }
        };
        let caption = format!("{}  ·  {}", self.labels[current], amount(current));
        let mut columns = div()
            .id("usage-plot")
            .tab_index(0)
            .aria_label(format!("{} · {caption}", label(metric)))
            .focus_visible(|s| s.bg(color(CODE)))
            .on_key_down(
                cx.listener(move |w, event: &gpui_kit::KeyDownEvent, _, cx| {
                    let chart = &mut w.preferences.chart;
                    chart.selected = match event.keystroke.key.as_str() {
                        "left" => chart.selected.saturating_sub(1),
                        "right" => (chart.selected + 1).min(last),
                        _ => return,
                    };
                    chart.preview = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .flex()
            .h(px(height))
            .items_end();
        for (i, bar) in bars.iter().enumerate() {
            let value = bar.amounts[metric as usize];
            let hint = format!("{} · {}", self.labels[i], amount(i));
            let active = current == i;
            let bar_height = (value / ceiling) as f32 * height;
            columns = columns.child(
                div()
                    .id(("usage-bar", i))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .justify_center()
                    .items_end()
                    .px(px(if narrow { 1. } else { 2. }))
                    .cursor_pointer()
                    .role(gpui_kit::Role::Button)
                    .aria_label(hint)
                    .hover(|s| s.bg(color(CODE)))
                    .on_click(cx.listener(move |w, _, _, cx| {
                        w.preferences.chart.selected = i;
                        cx.notify();
                    }))
                    .on_hover(cx.listener(move |w, over: &bool, _, cx| {
                        let chart = &mut w.preferences.chart;
                        if *over {
                            chart.preview = Some(i);
                        } else if chart.preview == Some(i) {
                            chart.preview = None;
                        } else {
                            return;
                        }
                        cx.notify();
                    }))
                    .when(value > 0., |col| {
                        col.child(
                            div()
                                .w_full()
                                .max_w(px(44.))
                                .h(px(bar_height.max(1.)))
                                .rounded_t(px(3.))
                                .bg(color(if active { ACCENT } else { (0xada5ec, 0x756ab5) })),
                        )
                    })
                    .when(value == 0. && active, |col| {
                        col.child(div().w_full().max_w(px(44.)).h(px(2.)).bg(color(ACCENT)))
                    }),
            );
        }
        self.plot_layout(columns, ticks, gutter, narrow, caption, cx)
    }

    fn plot_layout(
        &self,
        columns: impl IntoElement,
        ticks: Div,
        gutter: f32,
        narrow: bool,
        caption: String,
        cx: &mut Context<Workspace>,
    ) -> Div {
        let dates = report::short_dates();
        let bars = &self.series.bars;
        let n = bars.len();
        let last = n - 1;
        let count = if narrow || n < 7 { 3 } else { 5 };
        let mut labels = div().flex().text_xs().text_color(color(MUTED));
        for (i, bar) in bars.iter().enumerate() {
            let show = (0..count).any(|k| k * last / (count - 1) == i);
            let edge = n > count;
            let date = if i == last { &bar.last } else { &bar.first };
            labels = labels.child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .justify_center()
                    .when(edge && i == 0, |d| d.justify_start())
                    .when(edge && i == last, |d| d.justify_end())
                    .when(show, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .child(report::format(&dates, Date::parse(date))),
                        )
                    }),
            );
        }
        let current = self.selected;
        let previous = control("usage-prev", cx, move |w| {
            w.preferences.chart.selected = current.saturating_sub(1)
        })
        .ghost()
        .icon(Glyph::ChevronLeft)
        .size(px(34.))
        .disabled(current == 0)
        .accessibility_label(tr("Vorheriger Balken"));
        let next = control("usage-next", cx, move |w| {
            w.preferences.chart.selected = (current + 1).min(last)
        })
        .ghost()
        .icon(Glyph::ChevronRight)
        .size(px(34.))
        .disabled(current == last)
        .accessibility_label(tr("Nächster Balken"));
        stack()
            .gap_2()
            .pb_3()
            .child(
                div().relative().child(ticks).child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .left(px(gutter))
                        .right_0()
                        .child(columns),
                ),
            )
            .child(div().pl(px(gutter)).child(labels))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .pt_1()
                    .child(previous)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_center()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(caption),
                    )
                    .child(next),
            )
    }
}

fn label(metric: Metric) -> &'static str {
    match metric {
        Metric::Tokens => tr("Tokens gesamt"),
        Metric::WithoutCache => tr("Ohne Cache"),
        Metric::Requests => tr("Modellaufrufe"),
        Metric::Cost => tr("Bekannte Kosten"),
    }
}

fn formatter(metric: Metric) -> web_sys::js_sys::Function {
    report::formatter(if metric == Metric::Cost {
        r#"{"style":"currency","currency":"USD","maximumFractionDigits":6}"#
    } else {
        "{}"
    })
}

impl Preferences {
    pub(super) fn usage(
        &self,
        route: SettingsRoute,
        narrow: bool,
        cx: &mut Context<Workspace>,
    ) -> Div {
        let period = segment(
            "report-range",
            [tr("Dieser Monat"), tr("30 Tage"), tr("90 Tage")],
            None,
            self.period as usize,
            cx,
            |w, i, _| {
                w.preferences.period = report::Period::ALL[i];
                w.refresh_settings()
            },
        );
        let title = if matches!(self.period, report::Period::NinetyDays) {
            tr("Verbrauch je 7 Tage")
        } else {
            tr("Verbrauch pro Tag")
        };
        let header = section(title).child(period);
        let summary = self.block("usageReport", cx, |data, cx| {
            let items = rows(data, "usageReport");
            if items.is_empty() {
                return note(tr("Für diesen Zeitraum gibt es keine Nutzung."));
            }
            let summary = stack()
                .child(self.chart.metrics(narrow, cx))
                .child(self.chart.plot(narrow, cx))
                .child(divider());
            let mut notes = stack()
                .gap_1()
                .py_3()
                .text_sm()
                .line_height(px(21.))
                .text_color(color(MUTED));
            for (i, text) in report::explain(items).into_iter().enumerate() {
                notes = notes.child(
                    div()
                        .when(i == 0, |row| row.text_color(color(INK)))
                        .child(text),
                );
            }
            summary.child(notes)
        });
        page().child(
            group(
                header,
                panel().child(summary).child(divider()).child(
                    row(
                        tr("Detaillierter Bericht"),
                        tr("Eigener Zeitraum, Diagramme und Modelle"),
                    )
                    .child(link(route, Detail::Report, tr("Öffnen"))),
                ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(color(MUTED))
                    .child(tr("Kalendertage in UTC. Kosten in US-Dollar.")),
            ),
        )
    }
}
