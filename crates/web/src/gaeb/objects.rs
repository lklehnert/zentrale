//! GAEB 2000 nested objects. RTF contributes plain text only.
use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
struct Object {
    name: String,
    values: BTreeMap<String, String>,
    children: Vec<Object>,
}

impl Object {
    fn child(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|c| c.name == name)
    }
    fn value(&self, keys: &str) -> String {
        keys.split_whitespace()
            .find_map(|k| self.values.get(&k.to_lowercase()).filter(|s| !s.is_empty()))
            .cloned()
            .unwrap_or_default()
    }

    fn parse(source: &str) -> Option<Self> {
        let mut stack = vec![Object::default()];
        let lower = source.to_ascii_lowercase();
        let mut text = source.trim_start();
        for _ in 0..250000 {
            if text.is_empty() {
                return if stack.len() == 1 { stack.pop() } else { None };
            }
            let (field, rest) = text.split_once(']')?;
            let (tag, name) = field.split_once('[')?;
            if name.is_empty() || name.contains(['\r', '\n']) {
                return None;
            }
            let name = name.to_lowercase();
            if tag.is_empty() {
                let size = lower[lower.len() - rest.len()..].find("[end]")?;
                stack
                    .last_mut()?
                    .values
                    .insert(name, rtf(rest[..size].trim())?);
                text = &rest[size + 5..];
            } else {
                if tag.eq_ignore_ascii_case("#begin") && stack.len() < 32 {
                    stack.push(Object {
                        name,
                        ..Object::default()
                    });
                } else if tag.eq_ignore_ascii_case("#end") {
                    let last = stack.pop()?;
                    if last.name != name {
                        return None;
                    }
                    stack.last_mut()?.children.push(last);
                } else {
                    return None;
                }
                let skip = |c: char| c.is_ascii_digit();
                text = rest.trim_start_matches(skip);
                if text.len() < rest.len()
                    && let Some(n) = text.strip_prefix('|')
                {
                    text = n.trim_start_matches(skip);
                    if text.len() == n.len() {
                        return None;
                    }
                }
            }
            text = text.trim_start()
        }
        None
    }

    fn collect(&self, doc: &mut Bill, widths: &[usize], parts: &mut Vec<String>) -> Option<()> {
        if parts.len() > 10 {
            return None;
        }
        let offset: usize = widths.iter().take(parts.len()).sum();
        for c in &self.children {
            let kind = match c.name.as_str() {
                "lvbereich" => Kind::Group,
                "position" => Kind::Item,
                "hinweis" | "unterbeschreibung" => Kind::Note,
                _ => continue,
            };
            let raw = c.value("oz");
            if !raw.is_empty() {
                let part = if raw.len() > offset && raw.starts_with(&parts.concat()) {
                    raw.get(offset..)?
                } else {
                    &raw
                };
                parts.push(part.into());
            }
            let desc = c.child("beschreibung");
            let field = |key, other| {
                desc.map(|d| d.value(key))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| c.value(other))
            };
            doc.rows.push(Row {
                kind,
                oz: if raw.is_empty() {
                    String::new()
                } else {
                    parts.join(".")
                },
                title: field("kurztext", "beztx bez kurztext"),
                desc: field("langtext", "langtext"),
                qty: c.value("menge"),
                unit: c.value("me"),
                price: c.value("ep"),
                amount: if c.name == "lvbereich" {
                    c.value("summenachnl summe")
                } else {
                    c.value("gb")
                },
                ..Row::default()
            });
            c.collect(doc, widths, parts)?;
            if !raw.is_empty() {
                parts.pop();
            }
        }
        Some(())
    }
}

pub(super) fn parse(text: &str) -> Option<Bill> {
    let root = Object::parse(text)?;
    let gaeb = root.child("gaeb")?;
    let award = gaeb.child("vergabe")?;
    let lv = award.child("lv")?;
    let empty = Object::default();
    let info = lv.child("lvinfo").unwrap_or(&empty);
    let project = gaeb.child("prjinfo").unwrap_or(&empty);
    let mut doc = Bill::new("GAEB 2000", award.value("dp"))?;
    doc.title = info.value("bez name");
    doc.project = project.value("bez name");
    doc.currency = award.child("vergabeinfo").unwrap_or(&empty).value("wae");
    if doc.currency.is_empty() {
        doc.currency = project.value("wae")
    }
    doc.date = info.value("datum");
    if doc.date.is_empty() {
        doc.date = gaeb.child("gaebinfo").unwrap_or(&empty).value("datum")
    }
    let totals = info.child("summen").unwrap_or(info);
    doc.net = totals.value("summenachnl gesamt summe netto");
    doc.vat = totals.value("ust mwst");
    doc.gross = totals.value("summebrutto brutto");
    for (key, role) in [
        ("ag", "Auftraggeber"),
        ("an", "Bieter / Auftragnehmer"),
        ("baustelle", "Baustelle"),
        ("planer", "Planer"),
    ] {
        if let Some(p) = award.child(key).or_else(|| gaeb.child(key)) {
            doc.party(role, |keys| p.child("adresse").unwrap_or(p).value(keys));
        }
    }
    let mut widths = Vec::new();
    for level in info
        .children
        .iter()
        .filter(|o| o.name == "lvglied" && o.value("typ") != "Index")
    {
        let width = level.value("laenge").parse().ok()?;
        if widths.len() >= 10 || !(1..=14).contains(&width) {
            return None;
        }
        widths.push(width);
    }
    lv.collect(&mut doc, &widths, &mut Vec::new())?;
    (!doc.rows.is_empty() || !doc.title.is_empty()).then_some(doc)
}

fn rtf(input: &str) -> Option<String> {
    if !input.starts_with("{\\rtf") {
        return Some(input.into());
    }
    let mut text = input.chars().peekable();
    let mut result = Vec::<u16>::new();
    let mut state = (false, 1usize);
    let mut remaining = 0usize;
    let mut stack = Vec::new();
    let mut tokens = 0;
    let mut plain = false;
    while let Some(c) = text.next() {
        if !plain || matches!(c, '{' | '}' | '\\') {
            tokens += 1;
        }
        if tokens > 100000 {
            return None;
        }
        plain = false;
        let ch = match c {
            '{' => {
                if stack.len() >= 64 {
                    return None;
                }
                stack.push(state);
                continue;
            }
            '}' => {
                state = stack.pop()?;
                continue;
            }
            '\r' | '\n' => continue,
            '\\' => match text.next()? {
                '*' => {
                    state.0 = true;
                    continue;
                }
                '\'' => legacy::windows(
                    (text.next()?.to_digit(16)? * 16 + text.next()?.to_digit(16)?) as u8,
                ),
                '~' => ' ',
                '_' => '-',
                v @ ('\\' | '{' | '}') => v,
                v if v.is_ascii_alphabetic() => {
                    let mut cmd = String::from(v);
                    while let Some(ch) = text.next_if(char::is_ascii_alphabetic) {
                        cmd.push(ch)
                    }
                    let sign = text.next_if_eq(&'-').is_some();
                    let mut num = String::new();
                    while let Some(ch) = text.next_if(char::is_ascii_digit) {
                        num.push(ch)
                    }
                    text.next_if_eq(&' ');
                    if state.0 {
                        continue;
                    }
                    let arg = || num.parse::<i32>().ok().map(|n| if sign { -n } else { n });
                    match cmd.to_ascii_lowercase().as_str() {
                        "fonttbl" | "colortbl" | "stylesheet" | "info" | "pict" | "object"
                        | "fldinst" => state.0 = true,
                        "uc" => state.1 = arg().unwrap_or(1).clamp(0, 16) as usize,
                        "u" => {
                            result.push(arg()? as u16);
                            remaining = state.1;
                        }
                        "par" | "line" => result.push(10),
                        "tab" => result.push(9),
                        _ => (),
                    }
                    continue;
                }
                _ => continue,
            },
            v => {
                plain = true;
                v
            }
        };
        if state.0 {
            continue;
        }
        if remaining > 0 {
            remaining -= 1;
        } else {
            result.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
        }
    }
    Some(String::from_utf16_lossy(&result).trim().into())
}
