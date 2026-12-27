//! Read-only GAEB. Adapted from stuck-lehnert/sortsys at
//! 916c90de73c3fc8438720a6af8b88246efc26206 (AGPL-3.0-only), core/legacy.ts,
//! core/document.ts and canvas/gaebLayout.ts. Project directly to a bill.
//! Keep prices and quantities as decimals, including explicit zeroes.
mod legacy;
mod objects;
mod rich;
#[cfg(target_arch = "wasm32")]
mod viewer;
mod xml;
#[cfg(target_arch = "wasm32")]
pub(crate) use viewer::GaebViewer;

#[derive(Default)]
pub(crate) struct Bill {
    format: String,
    phase: String,
    title: String,
    project: String,
    date: String,
    currency: String,
    net: String,
    vat: String,
    gross: String,
    parties: Vec<(&'static str, Vec<String>)>,
    rows: Vec<Row>,
    dates: Vec<(&'static str, String)>,
    reference: String,
}

#[derive(Default, PartialEq, Eq)]
enum Kind {
    Group,
    #[default]
    Item,
    Note,
}

#[derive(Default)]
struct Row {
    kind: Kind,
    oz: String,
    title: String,
    desc: String,
    qty: String,
    unit: String,
    price: String,
    amount: String,
    provisional: bool,
    rich: Vec<rich::Part>,
    basis: String,
    costs: Vec<[String; 4]>,
}

fn join(parts: &[&str], sep: &str) -> String {
    parts
        .iter()
        .copied()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(sep)
}

fn phase(value: &str) -> Option<&'static str> {
    Some(match value {
        "31" => "Aufmaß",
        "52" => "Kalkulationsansätze",
        "80" => "Leistungskatalog",
        "81" => "Leistungsbeschreibung",
        "82" => "Kostenanschlag",
        "83" => "Angebotsaufforderung",
        "84" => "Angebot",
        "85" => "Nebenangebot",
        "86" => "Auftragserteilung",
        "87" => "Auftragsbestätigung",
        "89" => "Rechnung",
        "93" => "Preisanfrage",
        "94" => "Preisangebot",
        "96" => "Bestellung",
        "97" => "Lieferantenbestätigung",
        _ => return None,
    })
}

pub fn matches(name: &str, mime: &str) -> bool {
    let name = name.to_ascii_lowercase();
    mime.eq_ignore_ascii_case("application/vnd.gaeb+xml")
        || name.ends_with(".gaeb")
        || name.ends_with(".gaeb.xml")
        || name.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext.as_bytes(),
                [b'd' | b'p' | b'x', b'8', b'0'..=b'7' | b'9']
            ) || matches!(ext, "x31" | "x52" | "x93" | "x94" | "x96" | "x97")
        })
}

impl Bill {
    fn new(format: &str, dp: String) -> Option<Self> {
        phase(&dp)?;
        Some(Self {
            format: format.into(),
            phase: dp,
            ..Self::default()
        })
    }

    fn party(&mut self, role: &'static str, field: impl Fn(&str) -> String) {
        let city = join(&[&field("PCode PLZ"), &field("City Ort")], " ");
        let lines = [
            field("Name1 Name Firma"),
            field("Name2"),
            field("Name3"),
            field("Name4"),
            field("Contact Kontakt Ansprechpartner"),
            field("Street Strasse Straße Str"),
            city,
            field("Country Land"),
            field("Phone Telefon Tel"),
            field("Email E-Mail"),
        ];
        if lines.iter().any(|s| !s.is_empty()) {
            self.parties
                .push((role, lines.into_iter().filter(|s| !s.is_empty()).collect()));
        }
    }

    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > 20 * 1024 * 1024 {
            return None;
        }
        let source = legacy::decode(bytes)?;
        let head = source.trim_start();
        if head.starts_with('<') {
            return xml::parse(&source);
        }
        if head
            .get(..12)
            .is_some_and(|s| s.eq_ignore_ascii_case("#begin[GAEB]"))
        {
            objects::parse(head)
        } else {
            legacy::parse_90(&source)
        }
    }
}

fn number(value: &str, currency: Option<&str>, de: bool) -> String {
    if value.is_empty() || value.len() > 48 {
        return value.into();
    }
    let (sign, rest) = value.split_at(usize::from(value.starts_with(['-', '+'])));
    let (digits, fraction) = rest.split_once([',', '.']).unwrap_or((rest, ""));
    if digits.is_empty()
        || !digits
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
        || rest.ends_with([',', '.'])
    {
        return value.into();
    }
    let digits = digits.trim_start_matches('0');
    let mut result = sign.to_owned();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            result.push(if de { '.' } else { ',' });
        }
        result.push(c);
    }
    if digits.is_empty() {
        result.push('0');
    }
    let frac = fraction.trim_end_matches('0');
    if !frac.is_empty() || currency.is_some() {
        result.push(if de { ',' } else { '.' });
        result.push_str(frac);
        if currency.is_some() {
            for _ in frac.len()..2 {
                result.push('0')
            }
        }
    }
    if let Some(unit) = currency.filter(|s| !s.is_empty()) {
        result.push('\u{a0}');
        result.push_str(if matches!(unit, "EUR" | "EURO") {
            "€"
        } else {
            unit
        });
    }
    result
}

#[cfg(test)]
mod tests;
