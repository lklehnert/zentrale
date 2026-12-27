use super::{FAILED, MAX_RESULTS, Result, Value, result};

pub(super) fn parse(html: &str) -> Result<Vec<Value>> {
    if html.contains("anomaly-modal") {
        return Err("DuckDuckGo verlangt derzeit eine Bestätigung im Browser.".into());
    }
    let mut output = Vec::new();
    let mut title: Option<(String, String)> = None;
    for anchor in html.split("<a ").skip(1) {
        let Some((tag, body)) = anchor.split_once('>') else {
            continue;
        };
        let Some((body, _)) = body.split_once("</a>") else {
            continue;
        };
        let has = |class| {
            attribute(tag, "class")
                .is_some_and(|classes| classes.split_whitespace().any(|c| c == class))
        };
        if has("result__a") {
            if let Some((name, link)) = title.take()
                && let Some(result) = result(&name, &link, "")
            {
                output.push(result);
            }
            if let Some(link) = attribute(tag, "href").and_then(link) {
                title = Some((plain(body), link));
            }
        } else if has("result__snippet")
            && let Some((name, link)) = title.take()
            && let Some(result) = result(&name, &link, &plain(body))
        {
            output.push(result);
        }
        if output.len() == MAX_RESULTS {
            return Ok(output);
        }
    }
    if let Some((title, link)) = title
        && let Some(result) = result(&title, &link, "")
    {
        output.push(result);
    }
    if output.is_empty() && !html.contains("no-results") {
        return Err(FAILED.into());
    }
    Ok(output)
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let pattern = format!("{name}=\"");
    let (_, value) = tag.split_once(&pattern)?;
    value.split_once('"').map(|(value, _)| value)
}

fn link(raw: &str) -> Option<String> {
    let url = entities(raw);
    let redirect = url
        .strip_prefix("//duckduckgo.com/l/?")
        .or_else(|| url.strip_prefix("https://duckduckgo.com/l/?"))
        .or_else(|| url.strip_prefix("/l/?"));
    if let Some(query) = redirect {
        percent_decode(query.split('&').find_map(|p| p.strip_prefix("uddg="))?)
    } else {
        Some(url)
    }
}

fn percent_decode(text: &str) -> Option<String> {
    let mut bytes = text.bytes();
    let mut decoded = Vec::new();
    while let Some(b) = bytes.next() {
        decoded.push(if b == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            b
        });
    }
    String::from_utf8(decoded).ok()
}

fn plain(html: &str) -> String {
    let mut text = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            c if !tag => text.push(c),
            _ => {}
        }
    }
    entities(&text)
}

fn entities(raw: &str) -> String {
    let mut decoded = String::new();
    for (i, part) in raw.split('&').enumerate() {
        let entity = if i == 0 {
            None
        } else {
            part.split_once(';').and_then(|(name, rest)| {
                let c = match name {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    "nbsp" => ' ',
                    _ if name.starts_with("#x") => {
                        char::from_u32(u32::from_str_radix(&name[2..], 16).ok()?)?
                    }
                    _ => char::from_u32(name.strip_prefix('#')?.parse().ok()?)?,
                };
                Some((c, rest))
            })
        };
        if let Some((c, rest)) = entity {
            decoded.push(c);
            decoded.push_str(rest);
        } else {
            if i != 0 {
                decoded.push('&');
            }
            decoded.push_str(part);
        }
    }
    decoded
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duckduckgo_provides_direct_result_links_and_detects_challenges() {
        let output = parse(r#"
          <a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.test%2F%3Fa%3D1%26b%3D2&amp;rut=xyz">Title &amp; text</a>
          <a class="result__snippet" href="/">A <b>snippet</b> &#x2B; details.</a>
          <a class="result__a" href="https://example.net/">Another result</a>
        "#).unwrap();
        assert_eq!(output[0]["url"], "https://example.test/?a=1&b=2");
        assert_eq!(output[0]["title"], "Title & text");
        assert_eq!(output[0]["snippet"], "A snippet + details.");
        assert_eq!(output[1]["title"], "Another result");
        assert!(
            parse(r#"<div class="no-results"></div>"#)
                .unwrap()
                .is_empty()
        );
        assert!(parse("anomaly-modal").is_err());
    }
}
