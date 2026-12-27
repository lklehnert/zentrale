//! The read-only bill uses the same GPUI elements as the rest of the app.
use super::*;
use crate::{
    appearance::{CODE, INK, LINE, MUTED, current, label as tr},
    workspace::{
        color,
        response::{SelectableRun, prose},
    },
};
use gpui_kit::{
    Context, Div, Entity, FontWeight, Image, ImageFormat, ObjectFit, Stateful, StyledImage as _,
    Window,
    component::{
        Sizable as _,
        button::{Button, ButtonVariants as _},
        input::{Input, InputState},
    },
    div, img,
    prelude::*,
    px,
};
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

const BATCH: usize = 60;

pub(crate) struct GaebViewer {
    bill: Bill,
    mismatch: bool,
    input: Entity<InputState>,
    query: String,
    shown: Vec<usize>,
    opened: BTreeSet<usize>,
    limit: usize,
    images: HashMap<(usize, usize), Arc<Image>>,
}

impl GaebViewer {
    pub fn new(mut bill: Bill, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Positionen suchen")));
        cx.observe(&input, |this, input, cx| {
            let query = input.read(cx).value().trim().to_lowercase();
            if query != this.query {
                this.filter(query);
                cx.notify();
            }
        })
        .detach();
        let mut items = bill
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.kind == Kind::Item);
        let mut opened = BTreeSet::new();
        if let Some((index, _)) = items.next()
            && items.next().is_none()
        {
            opened.insert(index);
        }
        let mut images = HashMap::new();
        for (row, item) in bill.rows.iter_mut().enumerate() {
            for (index, part) in item.rich.iter_mut().enumerate() {
                if let rich::Part::Image { mime, bytes, .. } = part {
                    let format = match *mime {
                        "image/png" => ImageFormat::Png,
                        "image/jpeg" => ImageFormat::Jpeg,
                        "image/webp" => ImageFormat::Webp,
                        "image/gif" => ImageFormat::Gif,
                        _ => continue,
                    };
                    images.insert(
                        (row, index),
                        Arc::new(Image::from_bytes(format, std::mem::take(bytes))),
                    );
                }
            }
        }
        let mismatch = name.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext.as_bytes(),
                [
                    b'd' | b'D' | b'p' | b'P' | b'x' | b'X',
                    b'0'..=b'9',
                    b'0'..=b'9'
                ]
            ) && ext[1..] != bill.phase
        });
        Self {
            shown: (0..bill.rows.len()).collect(),
            bill,
            mismatch,
            input,
            query: String::new(),
            opened,
            limit: BATCH,
            images,
        }
    }

    fn filter(&mut self, query: String) {
        self.limit = BATCH;
        self.opened.clear();
        let mut parents: Vec<(usize, bool)> = Vec::new();
        let mut visible = vec![false; self.bill.rows.len()];
        for (index, row) in self.bill.rows.iter().enumerate() {
            if row.kind != Kind::Note {
                while parents.last().is_some_and(|(i, _)| {
                    !row.oz
                        .strip_prefix(&self.bill.rows[*i].oz)
                        .is_some_and(|p| p.starts_with('.'))
                }) {
                    parents.pop();
                }
            }
            let matches = [&row.oz, &row.title, &row.desc]
                .iter()
                .any(|text| text.to_lowercase().contains(&query));
            if matches || parents.last().is_some_and(|&(_, matches)| matches) {
                visible[index] = true;
                for (i, _) in &parents {
                    visible[*i] = true;
                }
            }
            if row.kind == Kind::Group && !row.oz.is_empty() {
                parents.push((
                    index,
                    matches || parents.last().is_some_and(|&(_, matches)| matches),
                ));
            }
        }
        self.shown = visible
            .into_iter()
            .enumerate()
            .filter_map(|(i, show)| show.then_some(i))
            .collect();
        self.query = query;
    }

    fn money(&self, value: &str) -> String {
        number(value, Some(&self.bill.currency), !current().english)
    }

    fn count(&self, value: &str) -> String {
        number(value, None, !current().english)
    }

    fn summary(&self) -> Div {
        let bill = &self.bill;
        let phase = tr(phase(&bill.phase).unwrap());
        let title = [bill.title.as_str(), &bill.project, phase]
            .into_iter()
            .find(|t| !t.is_empty())
            .unwrap_or_default();
        let subtitle = join(
            &[
                if title != bill.project {
                    &bill.project
                } else {
                    ""
                },
                phase,
                &bill.reference,
                &date(&bill.date),
            ],
            ", ",
        );
        let mut totals = div().flex().flex_wrap().gap_3();
        if !bill.net.is_empty() && !matches!(bill.phase.as_str(), "81" | "83" | "93") {
            totals = totals.child(metric(tr("Summe netto"), self.money(&bill.net)));
        }
        if !bill.vat.is_empty() {
            totals = totals.child(metric(tr("MwSt."), format!("{} %", self.count(&bill.vat))));
        }
        if !bill.gross.is_empty() {
            totals = totals.child(metric(tr("Gesamt brutto"), self.money(&bill.gross)));
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .min_w_0()
            .child(
                div()
                    .text_xs()
                    .text_color(color(MUTED))
                    .child(format!("{}, DA {}", bill.format, bill.phase)),
            )
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.to_owned()),
            )
            .when(!subtitle.is_empty() && subtitle != title, |summary| {
                summary.child(div().text_sm().text_color(color(MUTED)).child(subtitle))
            })
            .when(self.mismatch, |summary| {
                summary.child(tr("Die Austauschphase weicht von der Dateiendung ab."))
            })
            .when(
                !bill.net.is_empty() || !bill.vat.is_empty() || !bill.gross.is_empty(),
                |summary| summary.child(totals),
            )
            .when(
                !bill.parties.is_empty() || !bill.dates.is_empty(),
                |summary| {
                    summary.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_4()
                            .pt_1()
                            .children(
                                bill.parties
                                    .iter()
                                    .map(|(role, address)| metric(tr(role), address.join("\n"))),
                            )
                            .children(
                                bill.dates
                                    .iter()
                                    .map(|(label, value)| metric(tr(label), date(value))),
                            ),
                    )
                },
            )
    }

    fn details(&self, index: usize) -> Div {
        let row = &self.bill.rows[index];
        let mut detail = div().flex().flex_col().gap_1().min_w_0().py_2().text_sm();
        if row.rich.is_empty() {
            detail = detail.when(!row.desc.is_empty(), |d| {
                d.child(SelectableRun::plain("description", &row.desc))
            });
        }
        for (i, part) in row.rich.iter().enumerate() {
            let part = match part {
                rich::Part::Text(block) => prose(std::iter::once(block), false).into_any_element(),
                rich::Part::Image { alt, .. } => div()
                    .when_some(self.images.get(&(index, i)), |d, image| {
                        d.child(
                            img(image.clone())
                                .max_w_full()
                                .max_h(px(320.))
                                .object_fit(ObjectFit::Contain),
                        )
                    })
                    .when(!alt.is_empty(), |d| d.child(alt.clone()))
                    .into_any_element(),
            };
            detail = detail.child(div().id(i).child(part));
        }
        detail.children(row.costs.iter().map(|[name, qty, unit, value]| {
            join(&[name, &self.count(qty), unit, &self.money(value)], " ")
        }))
    }

    fn row(
        &self,
        index: usize,
        compact: bool,
        price: bool,
        amount: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = &self.bill.rows[index];
        let line = div()
            .id(index)
            .min_w_0()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(color(LINE));
        if row.kind != Kind::Item {
            let title = join(&[&row.oz, &row.title], "  ");
            return line
                .px_2()
                .py_2()
                .when(row.kind == Kind::Group, |r| r.bg(color(CODE)))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap_3()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(div().min_w_0().child(title))
                        .when(self.query.is_empty() && !row.amount.is_empty(), |r| {
                            r.child(self.money(&row.amount))
                        }),
                )
                .when(row.kind == Kind::Note, |r| r.child(self.details(index)));
        }
        let expandable = row.expandable();
        let open = self.opened.contains(&index);
        let qty = join(&[&self.count(&row.qty), &row.unit], " ");
        let mut unit = self.money(&row.price);
        if !unit.is_empty() && !row.basis.is_empty() && row.basis.parse::<f64>() != Ok(1.) {
            unit.push_str(&format!(" / {}", self.count(&row.basis)));
        }
        let total = self.money(&row.amount);
        let title = div()
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .items_start()
            .when(expandable, |d| {
                d.child(
                    Button::new("description-toggle")
                        .ghost()
                        .small()
                        .min_w_0()
                        .max_w_full()
                        .justify_start()
                        .accessibility_label(format!("{}, {}", row.oz, row.title))
                        .child(div().min_w_0().child(format!(
                            "{} {}",
                            if open { "−" } else { "+" },
                            row.title
                        )))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if !view.opened.insert(index) {
                                view.opened.remove(&index);
                            }
                            cx.notify();
                        })),
                )
            })
            .when(!expandable && !row.title.is_empty(), |d| {
                d.child(row.title.clone())
            })
            .when(row.provisional, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(color(MUTED))
                        .child(tr("Bedarfsposition")),
                )
            });
        let id = div()
            .w(px(90.))
            .flex_shrink_0()
            .text_color(color(MUTED))
            .child(row.oz.clone());
        line.child(
            div()
                .flex()
                .items_start()
                .min_w_0()
                .gap_2()
                .px_2()
                .py_2()
                .text_sm()
                .child(id)
                .child(title)
                .when(!compact, |r| {
                    r.child(figure(qty.clone(), 90.))
                        .when(price, |r| r.child(figure(unit.clone(), 125.)))
                        .when(amount, |r| r.child(figure(total.clone(), 125.)))
                }),
        )
        .when(compact, |r| {
            r.child(
                div()
                    .px_2()
                    .pb_2()
                    .text_xs()
                    .text_color(color(MUTED))
                    .child(join(&[&join(&[&qty, &unit], " × "), &total], ", ")),
            )
        })
        .when(open || row.title.is_empty() || !row.costs.is_empty(), |r| {
            r.child(div().px_2().child(self.details(index)))
        })
    }
}

fn date(s: &str) -> String {
    if s.len() == 10 && s.is_ascii() && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        let (y, m, d) = (&s[..4], &s[5..7], &s[8..]);
        if current().english {
            format!("{m}/{d}/{y}")
        } else {
            format!("{d}.{m}.{y}")
        }
    } else {
        s.into()
    }
}

fn metric(title: &str, value: String) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap_1()
        .child(
            div()
                .text_xs()
                .text_color(color(MUTED))
                .child(title.to_owned()),
        )
        .child(div().text_sm().child(value))
}

fn figure(value: String, width: f32) -> impl IntoElement {
    div().w(px(width)).flex_shrink_0().text_right().child(value)
}

impl Row {
    fn expandable(&self) -> bool {
        self.kind == Kind::Item
            && !self.title.is_empty()
            && (!self.desc.is_empty() || !self.rich.is_empty())
    }
}

impl Render for GaebViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = window.viewport_size().width < px(760.);
        let rows = &self.bill.rows;
        let items = rows.iter().filter(|r| r.kind == Kind::Item);
        let price = items.clone().any(|r| !r.price.is_empty());
        let amount = items.clone().any(|r| !r.amount.is_empty());
        let count = self
            .shown
            .iter()
            .filter(|&&i| rows[i].kind == Kind::Item)
            .count();
        let expandable = self
            .shown
            .iter()
            .take(self.limit)
            .copied()
            .filter(|&i| rows[i].expandable())
            .collect::<Vec<_>>();
        let collapse = expandable.iter().all(|i| self.opened.contains(i));
        let heading = tr(
            if matches!(self.bill.phase.as_str(), "93" | "94" | "96" | "97") {
                "Positionen"
            } else {
                "Leistungsverzeichnis"
            },
        );
        div()
            .flex()
            .flex_col()
            .gap_4()
            .min_w_0()
            .text_color(color(INK))
            .child(self.summary())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(170.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{heading} ({count})")),
                    )
                    .when(!rows.is_empty(), |bar| {
                        bar.child(Input::new(&self.input).w(px(230.)).max_w_full().small())
                    })
                    .when(expandable.len() > 1, |bar| {
                        bar.child(
                            Button::new("all-details")
                                .small()
                                .ghost()
                                .label(tr(if collapse {
                                    "Alle Langtexte ausblenden"
                                } else {
                                    "Alle Langtexte einblenden"
                                }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if collapse {
                                        this.opened.clear()
                                    } else {
                                        this.opened.extend(expandable.iter().copied())
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .when(!compact && !self.shown.is_empty(), |table| {
                        table.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .border_b_1()
                                .border_color(color(LINE))
                                .text_xs()
                                .text_color(color(MUTED))
                                .child(div().w(px(90.)).flex_shrink_0().child(tr("OZ")))
                                .child(div().flex_1().child(tr("Bezeichnung")))
                                .child(figure(tr("Menge").into(), 90.))
                                .when(price, |r| r.child(figure(tr("Einheitspreis").into(), 125.)))
                                .when(amount, |r| r.child(figure(tr("Gesamt").into(), 125.))),
                        )
                    })
                    .children(
                        self.shown
                            .iter()
                            .take(self.limit)
                            .map(|&i| self.row(i, compact, price, amount, cx)),
                    )
                    .when(self.shown.is_empty(), |list| {
                        list.child(tr(if rows.is_empty() {
                            "Keine Positionen vorhanden."
                        } else {
                            "Keine Treffer"
                        }))
                    }),
            )
            .when(self.limit < self.shown.len(), |list| {
                list.child(
                    Button::new("gaeb-more")
                        .label(tr("Mehr anzeigen"))
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.limit += BATCH;
                            cx.notify();
                        })),
                )
            })
    }
}
