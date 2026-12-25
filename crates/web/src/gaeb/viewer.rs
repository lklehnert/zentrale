use super::*;
use crate::{browser::window, forms::append};
use std::{cell::RefCell, collections::BTreeSet};
use wasm_bindgen::prelude::*;
use web_sys::{
    Element, Event, HtmlElement, HtmlInputElement, KeyboardEvent, MediaQueryList, js_sys::Function,
};

const BATCH: usize = 60;
fn attr(el: &Element, key: &str, value: &str) {
    el.set_attribute(key, value).unwrap()
}
fn button(parent: &Element, title: &str, key: &str) -> Element {
    let b = append(parent, "button", title);
    attr(&b, "type", "button");
    attr(&b, "data-action", key);
    b
}
fn action(parent: &Element, title: &str, key: &str, symbol: &str) {
    let b = button(parent, symbol, key);
    attr(&b, "aria-label", title);
    attr(&b, "title", title);
}

struct State {
    doc: Bill,
    de: bool,
    translate: Option<Function>,
    media: MediaQueryList,
    bar: Element,
    body: Element,
    search: HtmlInputElement,
    tools: Element,
    shown: Vec<usize>,
    opened: BTreeSet<usize>,
    saved: Option<BTreeSet<usize>>,
    limit: usize,
}

#[wasm_bindgen]
pub struct GaebViewer {
    root: Element,
    media: MediaQueryList,
    events: Closure<dyn Fn(Event)>,
}

const EVENTS: [&str; 3] = ["click", "input", "keydown"];
#[wasm_bindgen]
impl GaebViewer {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        name: &str,
        bytes: &[u8],
        de: bool,
        translate: Option<Function>,
    ) -> Result<GaebViewer, JsValue> {
        let doc = Bill::read(bytes).ok_or(JsValue::from_str("invalid-gaeb"))?;
        let media = window()
            .match_media("(width < 48rem)")?
            .ok_or(JsValue::NULL)?;
        root.set_text_content(None);
        let article = append(&root, "article", "");
        article.set_class_name("gaeb");
        append(&article, "style", include_str!("style.css"));
        let header = append(&article, "header", "");
        let bar = append(&article, "div", "");
        bar.set_class_name("gaeb-bar");
        let search = append(&bar, "input", "").unchecked_into::<HtmlInputElement>();
        search.set_type("search");
        search.set_hidden(true);
        let tools = append(&bar, "div", "");
        let body = append(&article, "section", "");
        append(
            &article,
            "small",
            &format!("{} · DA {}", doc.format, doc.phase),
        );
        let mut items = doc
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.kind == Kind::Item);
        let mut opened = BTreeSet::new();
        if let Some((i, _)) = items.next()
            && items.next().is_none()
        {
            opened.insert(i);
        }
        let state = State {
            shown: (0..doc.rows.len()).collect(),
            doc,
            de,
            translate,
            media: media.clone(),
            bar,
            body,
            search,
            tools,
            opened,
            saved: None,
            limit: BATCH,
        };
        state.summary(&header, name);
        state.draw();
        let state = RefCell::new(state);
        let events = Closure::<dyn Fn(Event)>::new(move |event: Event| {
            if let Ok(mut state) = state.try_borrow_mut() {
                state.handle(event)
            }
        });
        for event in EVENTS {
            root.add_event_listener_with_callback(event, events.as_ref().unchecked_ref())?;
        }
        media.add_event_listener_with_callback("change", events.as_ref().unchecked_ref())?;
        Ok(Self {
            root,
            media,
            events,
        })
    }
}
impl Drop for GaebViewer {
    fn drop(&mut self) {
        let handler = self.events.as_ref().unchecked_ref();
        for event in EVENTS {
            let _ = self
                .root
                .remove_event_listener_with_callback(event, handler);
        }
        let _ = self
            .media
            .remove_event_listener_with_callback("change", handler);
        self.root.set_text_content(None);
    }
}

impl State {
    fn t(&self, label: &str) -> String {
        self.translate
            .as_ref()
            .and_then(|f| {
                f.call1(&JsValue::NULL, &JsValue::from_str(label))
                    .ok()?
                    .as_string()
            })
            .unwrap_or_else(|| {
                if self.de {
                    label.to_owned()
                } else {
                    crate::translation::lookup(label)
                        .unwrap_or(label)
                        .to_owned()
                }
            })
    }
    fn money(&self, s: &str) -> String {
        number(s, Some(&self.doc.currency), self.de)
    }
    fn count(&self, s: &str) -> String {
        number(s, None, self.de)
    }
    fn date(&self, s: &str) -> String {
        if s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' && s.is_ascii() {
            let (y, m, d) = (&s[..4], &s[5..7], &s[8..]);
            if self.de {
                format!("{d}.{m}.{y}")
            } else {
                format!("{m}/{d}/{y}")
            }
        } else {
            s.into()
        }
    }
    fn summary(&self, header: &Element, name: &str) {
        let d = &self.doc;
        if let Some((_, ext)) = name.rsplit_once('.')
            && matches!(
                ext.as_bytes(),
                [
                    b'd' | b'D' | b'p' | b'P' | b'x' | b'X',
                    b'0'..=b'9',
                    b'0'..=b'9'
                ]
            )
            && ext[1..] != d.phase
        {
            attr(
                &append(
                    header,
                    "p",
                    &self.t("Die Austauschphase weicht von der Dateiendung ab."),
                ),
                "role",
                "status",
            );
        }
        let phase = self.t(phase(&d.phase).unwrap());
        let title = if d.title.is_empty() {
            &d.project
        } else {
            &d.title
        };
        append(header, "h2", if title.is_empty() { &phase } else { title });
        append(
            header,
            "p",
            &join(
                &[
                    if title != &d.project { &d.project } else { "" },
                    if title.is_empty() { "" } else { &phase },
                    &d.reference,
                    &self.date(&d.date),
                ],
                " · ",
            ),
        );
        let totals = append(header, "div", "");
        totals.set_class_name("gaeb-flow");
        if !d.net.is_empty() && !matches!(d.phase.as_str(), "81" | "83" | "93") {
            let vat = if d.vat.is_empty() {
                String::new()
            } else {
                format!(" · {} % {}", self.count(&d.vat), self.t("MwSt."))
            };
            append(
                &totals,
                "p",
                &format!("{}{}  {}", self.t("Summe netto"), vat, self.money(&d.net)),
            );
        }
        if !d.gross.is_empty() {
            append(
                &totals,
                "p",
                &format!("{}  {}", self.t("Gesamt brutto"), self.money(&d.gross)),
            );
        }
        let parties = append(header, "div", "");
        parties.set_class_name("gaeb-flow");
        for (role, lines) in &d.parties {
            let part = append(&parties, "div", "");
            append(&part, "small", &self.t(role));
            append(&part, "address", &lines.join("\n"));
        }
        let dates = append(header, "div", "");
        dates.set_class_name("gaeb-flow");
        for (title, value) in &d.dates {
            append(
                &dates,
                "span",
                &format!("{}  {}", self.t(title), self.date(value)),
            );
        }
        let label = self.t("Positionen suchen");
        self.search.set_placeholder(&label);
        attr(&self.search, "aria-label", &label);
    }

    fn filter(&mut self) {
        let key = self.search.value().trim().to_lowercase();
        self.limit = BATCH;
        self.opened.clear();
        let mut parents: Vec<(usize, bool)> = Vec::new();
        let mut chosen = vec![false; self.doc.rows.len()];
        for (i, r) in self.doc.rows.iter().enumerate() {
            if r.kind != Kind::Note {
                while parents.last().is_some_and(|(n, _)| {
                    !r.oz
                        .strip_prefix(&self.doc.rows[*n].oz)
                        .is_some_and(|tail| tail.starts_with('.'))
                }) {
                    parents.pop();
                }
            }
            let hit = !key.is_empty() && r.desc.to_lowercase().contains(&key);
            if hit && r.expandable() {
                self.opened.insert(i);
            }
            let matched = hit
                || key.is_empty()
                || [&r.oz, &r.title, &r.unit]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&key));
            if r.kind == Kind::Group {
                parents.push((i, matched));
            }
            if matched || parents.iter().any(|(_, hit)| *hit) {
                chosen[i] = true;
                for (n, _) in &parents {
                    chosen[*n] = true;
                }
            }
        }
        self.shown = chosen
            .iter()
            .enumerate()
            .filter_map(|(i, &yes)| yes.then_some(i))
            .collect();
    }
    fn handle(&mut self, event: Event) {
        let mut focus = None;
        match event.type_().as_str() {
            "input" => {
                self.filter();
                if self.bar.get_bounding_client_rect().top()
                    > self.body.get_bounding_client_rect().top()
                {
                    self.bar.scroll_into_view()
                }
            }
            "change" => (),
            kind => {
                let key = if kind == "keydown" {
                    if !event
                        .dyn_ref::<KeyboardEvent>()
                        .is_some_and(|k| k.key() == "Escape")
                        || self.saved.is_none()
                    {
                        return;
                    }
                    event.prevent_default();
                    event.stop_propagation();
                    "search".into()
                } else {
                    let Some(key) = event
                        .target()
                        .and_then(|v| v.dyn_into::<Element>().ok())
                        .and_then(|el| el.get_attribute("data-action"))
                    else {
                        return;
                    };
                    key
                };
                match key.as_str() {
                    "search" => {
                        if let Some(saved) = self.saved.take() {
                            self.search.set_value("");
                            self.search.set_hidden(true);
                            self.shown = (0..self.doc.rows.len()).collect();
                            self.opened = saved;
                            self.limit = BATCH;
                            focus = Some(key);
                        } else {
                            self.saved = Some(self.opened.clone());
                            self.search.set_hidden(false);
                            let _ = self.search.focus();
                        }
                    }
                    "more" => self.limit += BATCH,
                    "fold" => {
                        self.opened.clear();
                        focus = Some("unfold".into());
                    }
                    "unfold" => {
                        self.opened.extend(self.shown.iter().copied());
                        focus = Some("fold".into());
                    }
                    _ => {
                        let Ok(i) = key.parse::<usize>() else { return };
                        if !self.opened.insert(i) {
                            self.opened.remove(&i);
                        }
                        focus = Some(key);
                    }
                }
            }
        }
        self.draw();
        if let Some(key) = focus
            && let Some(root) = self.bar.parent_element()
            && let Ok(Some(el)) = root.query_selector(&format!(r#"[data-action="{key}"]"#))
        {
            let _ = el.unchecked_into::<HtmlElement>().focus();
        }
    }

    fn draw(&self) {
        let rows = &self.doc.rows;
        let items = rows.iter().filter(|r| r.kind == Kind::Item);
        let scope = items.clone().any(|r| {
            !r.title.is_empty() || !r.desc.is_empty() || r.provisional || !r.costs.is_empty()
        });
        let price = items.clone().any(|r| !r.price.is_empty());
        let amount = items.clone().any(|r| !r.amount.is_empty());
        let narrow = self.media.matches();
        let compact = scope && narrow;
        let cols = if compact {
            1
        } else {
            2 + usize::from(scope) + usize::from(price) + usize::from(amount)
        };
        let title = self.t(
            if matches!(self.doc.phase.as_str(), "93" | "94" | "96" | "97") {
                "Positionen"
            } else {
                "Leistungsverzeichnis"
            },
        );
        self.tools.set_text_content(None);
        self.body.set_text_content(None);
        let count = self
            .shown
            .iter()
            .filter(|&&i| rows[i].kind == Kind::Item)
            .count();
        let count = self.count(&count.to_string());
        if self.saved.is_none() {
            append(&self.tools, "h3", &format!("{title} ({count})"));
        } else {
            attr(&append(&self.tools, "span", &count), "role", "status");
        }
        let mut expandable = self.shown.iter().filter(|&&i| rows[i].expandable());
        if expandable.clone().take(2).count() == 2 {
            if expandable.all(|i| self.opened.contains(i)) {
                action(
                    &self.tools,
                    &self.t("Alle Langtexte ausblenden"),
                    "fold",
                    "−",
                );
            } else {
                action(
                    &self.tools,
                    &self.t("Alle Langtexte einblenden"),
                    "unfold",
                    "+",
                );
            }
        }
        if !rows.is_empty() {
            let (name, symbol) = if self.saved.is_none() {
                ("Positionen suchen", "⌕")
            } else {
                ("Suche schließen", "×")
            };
            action(&self.tools, &self.t(name), "search", symbol);
        }
        if self.shown.is_empty() {
            let msg = if rows.is_empty() {
                "Keine Positionen vorhanden."
            } else {
                "Keine Treffer"
            };
            attr(&append(&self.body, "p", &self.t(msg)), "role", "status");
            return;
        }
        let table = append(&self.body, "table", "");
        attr(&table, "aria-label", &title);
        if !compact {
            let tr = append(&append(&table, "thead", ""), "tr", "");
            for (show, label) in [
                (true, "OZ"),
                (scope, "Bezeichnung"),
                (true, "Menge"),
                (price, if narrow { "EP" } else { "Einheitspreis" }),
                (amount, "Gesamt"),
            ] {
                if show {
                    let cell = append(&tr, "th", &self.t(label));
                    attr(&cell, "scope", "col");
                    if label == "Bezeichnung" {
                        cell.set_class_name("gaeb-title")
                    }
                }
            }
        }
        for &i in self.shown.iter().take(self.limit) {
            let row = &rows[i];
            let body = append(&table, "tbody", "");
            let tr = append(&body, "tr", "");
            let full = |parent: &Element| {
                let td = append(parent, "td", "");
                attr(&td, "colspan", &cols.to_string());
                td
            };
            if row.kind != Kind::Item {
                let td = full(&tr);
                append(&td, "span", &join(&[&row.oz, &row.title], "  "));
                if row.kind == Kind::Group {
                    td.set_class_name("gaeb-group");
                    if self.search.value().trim().is_empty() {
                        append(&td, "span", &self.money(&row.amount));
                    }
                } else {
                    row.detail(&td);
                }
                continue;
            }
            let open = self.opened.contains(&i) && row.expandable();
            let cell = append(&tr, "td", &row.oz);
            if scope {
                let label = if compact {
                    cell.clone()
                } else {
                    append(&tr, "td", "")
                };
                label.set_class_name("gaeb-title");
                if row.expandable() {
                    attr(
                        &button(&label, &row.title, &i.to_string()),
                        "aria-expanded",
                        if open { "true" } else { "false" },
                    );
                } else if row.title.is_empty() {
                    row.detail(&label)
                } else {
                    append(&label, "span", &row.title);
                }
                if row.provisional {
                    append(&label, "small", &self.t("Bedarfsposition"));
                }
            }
            let quantity = join(&[&self.count(&row.qty), &row.unit], " ");
            let mut unit = self.money(&row.price);
            if !unit.is_empty() && !row.basis.is_empty() && row.basis.parse::<f64>() != Ok(1.) {
                unit.push_str(&format!(" / {}", self.count(&row.basis)))
            }
            let total = self.money(&row.amount);
            if compact {
                let figures = append(&cell, "div", "");
                figures.set_class_name("gaeb-group");
                let qty = if quantity.is_empty() && !unit.is_empty() {
                    format!("{} {unit}", self.t("EP"))
                } else {
                    join(&[&quantity, &unit], " × ")
                };
                append(&figures, "span", &qty);
                append(&figures, "span", &total);
            } else {
                append(&tr, "td", &quantity);
                if price {
                    append(&tr, "td", &unit);
                }
                if amount {
                    append(&tr, "td", &total);
                }
            }
            if open || !row.costs.is_empty() {
                let detail = full(&append(&body, "tr", ""));
                if open {
                    row.detail(&detail)
                }
                for [name, qty, unit, value] in &row.costs {
                    append(
                        &detail,
                        "div",
                        &join(&[name, &self.count(qty), unit, &self.money(value)], " "),
                    );
                }
            }
        }
        if self.limit < self.shown.len() {
            button(&self.body, &self.t("Mehr anzeigen"), "more");
        }
    }
}
