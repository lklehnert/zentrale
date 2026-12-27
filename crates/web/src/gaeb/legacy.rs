use super::*;
use std::collections::BTreeMap;

pub(super) fn windows(byte: u8) -> char {
    const C1: [u16; 32] = [
        0x20ac, 0x0081, 0x201a, 0x0192, 0x201e, 0x2026, 0x2020, 0x2021, 0x02c6, 0x2030, 0x0160,
        0x2039, 0x0152, 0x008d, 0x017d, 0x008f, 0x0090, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022,
        0x2013, 0x2014, 0x02dc, 0x2122, 0x0161, 0x203a, 0x0153, 0x009d, 0x017e, 0x0178,
    ];
    if (128..160).contains(&byte) {
        char::from_u32(u32::from(C1[usize::from(byte - 128)])).unwrap()
    } else {
        char::from(byte)
    }
}

pub(super) fn decode(bytes: &[u8]) -> Option<String> {
    if matches!(bytes, [255, 254, ..] | [254, 255, ..]) {
        if !bytes.len().is_multiple_of(2) {
            return None;
        }
        let word = if bytes[0] == 255 {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        };
        return String::from_utf16(
            &bytes[2..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| word([p[0], p[1]]))
                .collect::<Vec<_>>(),
        )
        .ok();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Some(s.trim_start_matches('\u{feff}').to_owned());
    }
    let text: String = bytes.iter().copied().map(windows).collect();
    if text.trim_start().starts_with('<') {
        let decl = text.trim_start().split_once("?>")?.0.to_ascii_lowercase();
        let enc = decl
            .strip_prefix("<?xml")?
            .split_once("encoding")?
            .1
            .trim()
            .strip_prefix('=')?
            .trim_start();
        return [
            "\"iso-8859-1\"",
            "'iso-8859-1'",
            "\"windows-1252\"",
            "'windows-1252'",
        ]
        .iter()
        .any(|label| enc.starts_with(label))
        .then_some(text);
    }
    let dos = text
        .to_ascii_lowercase()
        .split_once("[zeichensatz]")
        .is_some_and(|(_, s)| {
            ["oem", "dos", "cp850"]
                .iter()
                .any(|name| s.trim_start().starts_with(name))
        });
    if !dos
        && !bytes
            .iter()
            .any(|b| matches!(b, 0x81 | 0x8d | 0x8f | 0x90 | 0x9d))
    {
        return Some(text);
    }
    let oem: Vec<_> = concat!(
        "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜø£Ø×ƒ",
        "áíóúñÑªº¿®¬½¼¡«»░▒▓│┤ÁÂÀ©╣║╗╝¢¥┐",
        "└┴┬├─┼ãÃ╚╔╩╦╠═╬¤ðÐÊËÈıÍÎÏ┘┌█▄¦Ì▀",
        "ÓßÔÒõÕµþÞÚÛÙýÝ¯´\u{ad}±‗¾¶§÷¸°¨\u{b7}¹³²■\u{a0}",
    )
    .chars()
    .collect();
    Some(
        bytes
            .iter()
            .map(|&b| {
                if b < 128 {
                    char::from(b)
                } else {
                    oem[(b - 128) as usize]
                }
            })
            .collect(),
    )
}

fn fixed(s: &str, scale: usize) -> Option<String> {
    if s.is_empty() {
        return Some(String::new());
    }
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut price = format!("{digits:0>width$}", width = scale + 1);
    price.insert(price.len() - scale, '.');
    if s.starts_with('-') {
        price.insert(0, '-')
    }
    Some(price)
}

fn position(raw: &[char], mask: &str, group: bool) -> Option<String> {
    let mut parts = Vec::new();
    let mut i = 0;
    for marker in ['1', '2', '3', '4', 'P'] {
        let width = mask.matches(marker).count();
        if width == 0 {
            continue;
        }
        let part = raw
            .get(i..i + width)?
            .iter()
            .collect::<String>()
            .trim()
            .to_owned();
        i += width;
        if !part.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        parts.push(part);
    }
    if group {
        while parts.last().is_some_and(String::is_empty) {
            parts.pop();
        }
    }
    if parts.is_empty() || parts.iter().any(String::is_empty) {
        return None;
    }
    let mut oz = parts.join(".");
    if !group && mask.ends_with('I') {
        oz.push_str(raw[i..].iter().collect::<String>().trim())
    }
    Some(oz)
}

pub(super) fn parse_90(text: &str) -> Option<Bill> {
    let lines = text
        .trim_end()
        .trim_end_matches('\u{1a}')
        .split(['\r', '\n'])
        .filter(|line| !line.trim().is_empty())
        .enumerate();
    let mut lines = lines.map(|(i, line)| {
        let row: Vec<_> = line.chars().take(81).collect();
        if i >= 250000 || row.len() != 80 || !row[74..].iter().all(char::is_ascii_digit) {
            return None;
        }
        let tag = row[..2].iter().collect::<String>();
        (tag.chars().all(|c| c.is_ascii_digit()) || matches!(tag.as_str(), "T0" | "T1" | "T9"))
            .then_some((tag, row))
    });
    let (mut tag, mut header) = lines.next()??;
    if tag == "T0" {
        loop {
            let (part, _) = lines.next()??;
            if part == "T9" {
                break;
            }
            if part != "T1" && !part.starts_with('7') {
                return None;
            }
        }
        (tag, header) = lines.next()??;
    }
    if tag != "00" {
        return None;
    }
    let mask = header[62..71].iter().collect::<String>();
    let mask = mask.trim().trim_end_matches('0');
    let mut tail = mask;
    for mark in ['1', '2', '3', '4'] {
        tail = tail.trim_start_matches(mark)
    }
    if !tail.starts_with('P') || !matches!(tail.trim_start_matches('P'), "" | "I") {
        return None;
    }
    let mut doc = Bill::new("GAEB 90", header[10..12].iter().collect())?;
    let mut positions = BTreeMap::new();
    let mut current: Option<usize> = None;
    for row in lines {
        let (tag, chars) = row?;
        let field = |a: usize, b: usize| chars[a..b].iter().collect::<String>().trim().to_owned();
        let tag = tag.as_str();
        let raw = &chars[2..11];
        match tag {
            "01" => {
                doc.title = field(2, 42);
                doc.date = field(42, 72)
                    .split_whitespace()
                    .find(|s| {
                        matches!(s.len(), 8..=10)
                            && s.as_bytes()[2] == b'.'
                            && s.as_bytes()[5] == b'.'
                    })
                    .unwrap_or("")
                    .into();
            }
            "02" => doc.project = field(2, 62),
            "03" | "04" if !field(2, 72).is_empty() => doc.parties.push((
                if tag == "03" {
                    "Auftraggeber"
                } else {
                    "Bieter / Auftragnehmer"
                },
                vec![field(2, 72)],
            )),
            "08" => doc.currency = field(2, 6),
            "11" | "20" | "24" => {
                let group = tag == "11";
                current = Some(doc.rows.len());
                if group {
                    positions.insert(raw.to_vec(), doc.rows.len());
                }
                doc.rows.push(Row {
                    kind: if group { Kind::Group } else { Kind::Note },
                    oz: if group {
                        position(raw, mask, true)?
                    } else {
                        String::new()
                    },
                    ..Row::default()
                });
            }
            "21" | "22" | "23" => {
                let index = *positions.entry(raw.to_vec()).or_insert(doc.rows.len());
                if index == doc.rows.len() {
                    doc.rows.push(Row {
                        oz: position(raw, mask, false)?,
                        ..Row::default()
                    })
                }
                current = Some(index);
                let r = &mut doc.rows[index];
                if tag == "21" {
                    r.qty = fixed(&field(23, 34), 3)?;
                    r.unit = field(34, 38);
                    r.provisional = matches!(chars[12], 'E' | 'M');
                } else {
                    r.price = fixed(&field(12, 23), if chars[22] == ' ' { 2 } else { 3 })?;
                    r.amount = fixed(&field(24, 36), 2)?;
                }
            }
            "12" | "25" | "26" => {
                if let Some(index) = current {
                    let r = &mut doc.rows[index];
                    if tag == "26" {
                        if !r.desc.is_empty() {
                            r.desc.push('\n')
                        }
                        r.desc
                            .push_str(chars[5..60].iter().collect::<String>().trim_end());
                    } else {
                        if !r.title.is_empty() {
                            r.title.push(' ')
                        }
                        r.title.push_str(&field(2, 72));
                    }
                }
            }
            "31" | "33" => current = None,
            "32" => {
                if let Some(&index) = positions.get(raw)
                    && doc.rows[index].kind == Kind::Group
                {
                    doc.rows[index].amount = fixed(&field(12, 24), 2).unwrap_or_default();
                }
            }
            "99" => {
                doc.net = fixed(&field(2, 14), 2)?;
                if chars[21..37].iter().all(char::is_ascii_digit) {
                    doc.vat = fixed(&field(21, 25), 2)?;
                    doc.gross = fixed(&field(25, 37), 2)?;
                }
            }
            _ => (),
        }
    }
    (!doc.rows.is_empty() || !doc.title.is_empty()).then_some(doc)
}
