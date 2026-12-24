use super::*;
use crate::patch::Coordinates;
use forms::{append, load, rows, text};
use web_sys::{Element, HtmlButtonElement};

pub(super) fn panel(title: &str) -> Element {
    let body = Form::new(title, "Schließen", "", json!({})).preview("section");
    body.set_class_name("preview activity");
    body
}

fn section(parent: &Element, title: &str, open: bool) -> Element {
    let group = append(parent, "details", "");
    append(&group, "summary", title);
    if open {
        let _ = group.set_attribute("open", "");
    }
    group
}

fn block(parent: &Element, label: &str, value: &str) {
    if value.is_empty() {
        return;
    }
    if !label.is_empty() {
        append(parent, "h2", label);
    }
    append(parent, "pre", value);
}

// Preserve line numbers across pages. No markup supplied by a tool is
// ever interpreted as HTML.
fn page(parent: &Element, patch: Rc<str>, mut start: usize, mut cursor: Coordinates) {
    for line in patch[start..].split_inclusive('\n').take(80) {
        let (class, number) = cursor.line(line);
        let row = append(parent, "span", line);
        row.set_class_name(class);
        let _ = row.set_attribute("data-lines", &number);
        start += line.len();
    }
    if start == patch.len() {
        return;
    }
    let more: HtmlButtonElement = append(parent, "button", "Weitere Zeilen").unchecked_into();
    more.set_type("button");
    let action = Closure::once_into_js(move |event: web_sys::Event| {
        let button: Element = event.current_target().unwrap().unchecked_into();
        if let Some(parent) = button.parent_element() {
            button.remove();
            page(&parent, patch, start, cursor);
        }
    });
    more.set_onclick(Some(action.unchecked_ref()));
}

pub(super) fn diff(parent: &Element, change: &Value) {
    let title = format!(
        "{}   +{}  −{}",
        text(change, "path"),
        change["added"],
        change["removed"]
    );
    let group = section(parent, &title, true);
    let note = match text(change, "notice") {
        "binary" => "Binärdatei ohne Textvergleich",
        "too_large" => "Datei zu groß für einen Textvergleich",
        "unavailable" => "Vorherige Version nicht verfügbar",
        "directory" => "Verzeichnis entfernt",
        "worktree_truncated" => "Änderungen werden gekürzt angezeigt",
        "" if change["truncated"] == true => "Änderungen werden gekürzt angezeigt",
        other => other,
    };
    if !note.is_empty() {
        append(&group, "p", note);
    }
    let patch = text(change, "patch");
    if !patch.is_empty() {
        let pre = append(&group, "pre", "");
        pre.set_class_name("patch");
        page(&pre, Rc::from(patch), 0, Coordinates::default());
    }
}

impl Workspace {
    pub(super) fn activity(&mut self) {
        self.details(None)
    }

    pub(super) fn details(&self, id: Option<&str>) {
        let chat = self
            .private
            .as_ref()
            .map_or(&self.chat, |p| &p.session.chat);
        let body = panel("Aktivitäten und Änderungen");
        for item in chat
            .messages
            .iter()
            .filter(|m| id.is_none_or(|key| key == m.id))
        {
            if item.role == "tool" && !item.content.is_empty() {
                let group = section(
                    &body,
                    item.tool_name.as_deref().unwrap_or("Werkzeug"),
                    id.is_some(),
                );
                block(&group, "", &item.content);
            }
            for entry in &item.activities {
                let group = section(&body, text(entry, "name"), id.is_some());
                let why = text(entry, "justification");
                if !why.is_empty() {
                    append(&group, "p", why);
                }
                block(&group, "Argumente", text(entry, "arguments"));
                block(&group, "Ausgabe", text(entry, "content"));
            }
            for change in item
                .changes
                .iter()
                .chain(item.change.iter().filter(|_| item.changes.is_empty()))
            {
                diff(&body, change);
            }
        }
        if body.child_element_count() == 0 {
            append(
                &body,
                "p",
                "Im geladenen Verlauf gibt es noch keine Aktivitäten.",
            );
        }
    }

    pub(super) fn usage(&mut self) {
        let Some(agent) = &self.chat.agent else {
            return;
        };
        load("query($id:String!){
          usageSummary(agentId:$id){inputTokens outputTokens cacheInputTokens cacheReadTokens cacheWriteTokens
            unknownTokenCounts unknownCacheWrites realCost fictionalCost estimated unknownPrices requestCount}
          inferenceTraces(agentId:$id,limit:30){purpose modelId reasoningLevel createdAt durationMillis outcome
            prefixChange sharedMessages messageCount estimatedSystemTokens estimatedToolTokens estimatedConversationTokens
            estimatedRuntimeTokens inputTokens outputTokens cachedTokens tokensKnown cacheReadKnown
            attempts{number transport outcome durationMillis sentBytes tokensKnown}}}",
          json!({"id":agent.id}), usage_panel);
    }
}

fn usage_panel(data: Value) {
    let body = panel("Verbrauch und Diagnose");
    let totals = &data["usageSummary"];
    let number = |key: &str| totals[key].as_f64().unwrap_or(0.);
    let cost = |key: &str| {
        format!(
            "{}{:.4} USD",
            if totals["estimated"] == true {
                "≈ "
            } else {
                ""
            },
            number(key)
        )
    };
    let metrics = append(&body, "dl", "");
    for (name, value) in [
        ("Anfragen", number("requestCount").to_string()),
        ("Eingabe", format!("{} Tokens", number("inputTokens"))),
        ("Ausgabe", format!("{} Tokens", number("outputTokens"))),
        ("Kosten", cost("realCost")),
        ("Vergleichskosten", cost("fictionalCost")),
        (
            "Cache gelesen",
            if number("cacheInputTokens") > 0. {
                format!(
                    "{:.0} %",
                    100. * number("cacheReadTokens") / number("cacheInputTokens")
                )
            } else {
                "Nicht gemeldet".into()
            },
        ),
        (
            "Cache geschrieben",
            format!("{} Tokens", number("cacheWriteTokens")),
        ),
    ] {
        append(&metrics, "dt", name);
        append(&metrics, "dd", &value);
    }
    for (key, label) in [
        ("unknownPrices", "vollständige Preise"),
        ("unknownTokenCounts", "genaue Tokenzahlen"),
        ("unknownCacheWrites", "Cache-Schreibdaten"),
    ] {
        if number(key) > 0. {
            append(
                &body,
                "p",
                &format!("Bei {} Anfragen fehlen {label}.", number(key)),
            );
        }
    }
    append(&body, "h2", "Letzte Modellrunden");
    if rows(&data, "inferenceTraces").is_empty() {
        append(&body, "p", "Noch keine Diagnose verfügbar.");
        return;
    }
    append(
        &body,
        "p",
        "Die Kontextanteile sind Schätzungen. Auch fehlgeschlagene Versuche können Kosten verursachen.",
    );
    for r in rows(&data, "inferenceTraces") {
        let group = section(
            &body,
            &format!(
                "{} · {} · {} ms · {}",
                text(r, "modelId"),
                text(r, "purpose"),
                r["durationMillis"],
                text(r, "outcome")
            ),
            false,
        );
        append(
            &group,
            "p",
            &format!("{} · {}", text(r, "createdAt"), text(r, "reasoningLevel")),
        );
        if r["tokensKnown"] == true {
            append(
                &group,
                "p",
                &format!(
                    "{} Tokens eingehend · {} ausgehend",
                    r["inputTokens"], r["outputTokens"]
                ),
            );
        }
        if r["cacheReadKnown"] == true {
            append(
                &group,
                "p",
                &format!("{} Tokens aus dem Cache", r["cachedTokens"]),
            );
        }
        append(
            &group,
            "p",
            &format!(
                "Kontext · System {} · Werkzeuge {} · Verlauf {} · Laufzeit {}",
                r["estimatedSystemTokens"],
                r["estimatedToolTokens"],
                r["estimatedConversationTokens"],
                r["estimatedRuntimeTokens"]
            ),
        );
        append(
            &group,
            "p",
            &format!(
                "{} von {} Nachrichten unverändert · {}",
                r["sharedMessages"],
                r["messageCount"],
                text(r, "prefixChange")
            ),
        );
        for a in rows(r, "attempts") {
            append(
                &group,
                "pre",
                &format!(
                    "#{}  {}  {} ms  {} Bytes  {}{}",
                    a["number"],
                    text(a, "transport"),
                    a["durationMillis"],
                    a["sentBytes"],
                    text(a, "outcome"),
                    if a["tokensKnown"] == true {
                        ""
                    } else {
                        " · Tokenzahl unbekannt"
                    }
                ),
            );
        }
    }
}
